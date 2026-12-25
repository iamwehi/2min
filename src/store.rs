//! The user's Lua files, with a snapshot taken before each agent change.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io};

use crate::bookmarks::Bookmark;
use crate::sessions::Session;

pub type Files = BTreeMap<String, String>;
const KEEP: usize = 50;

#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

/// The only names that exist as far as the agent is concerned.
pub fn valid_name(name: &str) -> bool {
    name == "init.lua"
        || name
            .strip_prefix("plugins/")
            .and_then(|rest| rest.strip_suffix(".lua"))
            .is_some_and(|stem| {
                !stem.is_empty()
                    && stem.len() <= 64
                    && stem.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
            })
}

pub fn defaults() -> Files {
    Files::from([
        ("init.lua".into(), include_str!("../assets/init.lua").into()),
        ("plugins/web.lua".into(), include_str!("../assets/plugins/web.lua").into()),
    ])
}

/// Earlier versions of the default interface. A copy nobody edited is replaced by the current one.
const PREVIOUS: [&str; 2] =
    [include_str!("../assets/previous/init-1.lua"), include_str!("../assets/previous/init-2.lua")];

/// Changes to the default interface that edited copies get too. A step applies where all of its old
/// texts are still as shipped, and at most once, so nobody's own changes are lost or reverted.
const STEPS: [&[(&str, &str)]; 3] = [
    &[(r##"ui.input{ placeholder = "Search, or @ to change me", size"##, r##"ui.input{ placeholder = s.mode == "agent" and "Describe a change" or "Search, or @ to change me", size"##)],
    &[(r##"message = "Describe a change and press ↵.  @undo reverts the last one."""##, r##"message = #s.results > 0 and "Pick a session to continue, or type a new request."
      or "Type a request and press ↵.  undo reverts the last change."""##)],
    &[
        (r##"local function badge(ui, t, s)
"##, concat!(include_str!("../assets/previous/session_view.lua"), r##"local function badge(ui, t, s)
"##)),
        (r##"    return ui.column{
      width = "fill", padding = 10, gap = 6,
"##, r##"    return ui.column{
      width = "fill", height = s.session and s.height or nil, padding = 10, gap = 6,
"##),
        (r##"      agent and agent_panel(ui, t, s),
"##, r##"      agent and not s.session and agent_panel(ui, t, s),
      s.session and session_view(ui, t, s),
"##),
    ],
];

/// The interface with the steps after the first `done` applied, or None if nothing changes.
fn upgraded(text: &str, done: usize) -> Option<String> {
    if PREVIOUS.contains(&text) {
        return defaults().remove("init.lua");
    }
    let mut new = text.to_owned();
    for step in STEPS.iter().skip(done) {
        let fresh = step.iter().all(|(old, with)| new.matches(old).count() == 1 && !new.contains(with));
        if fresh {
            new = step.iter().fold(new, |text, (old, with)| text.replace(old, with));
        }
    }
    let files = Files::from([("init.lua".into(), new.clone())]);
    (new != text && crate::lua::Host::load(&files).is_ok()).then_some(new)
}

fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let staged = path.with_extension("tmp");
    fs::write(&staged, text)?;
    fs::rename(staged, path)
}

fn read(root: &Path) -> io::Result<Files> {
    let mut files = Files::new();
    match fs::read_to_string(root.join("init.lua")) {
        Ok(text) => drop(files.insert("init.lua".into(), text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let entries = match fs::read_dir(root.join("plugins")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(files),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let name = format!("plugins/{}", entry.file_name().to_string_lossy());
        if valid_name(&name) {
            files.insert(name, fs::read_to_string(entry.path())?);
        }
    }
    Ok(files)
}

impl Store {
    pub fn open() -> io::Result<Self> {
        let root = match std::env::var_os("TWOMIN_HOME") {
            Some(root) => PathBuf::from(root),
            None => PathBuf::from(std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?)
                .join(".config/2min"),
        };
        Self::at(root)
    }

    pub fn at(root: PathBuf) -> io::Result<Self> {
        let store = Self { root };
        if !store.root.join("init.lua").exists() {
            for (name, text) in defaults() {
                if !store.root.join(&name).exists() {
                    write(&store.root.join(name), &text)?;
                }
            }
        } else {
            store.upgrade()?;
        }
        write(&store.root.join("steps.json"), &STEPS.len().to_string())?;
        Ok(store)
    }

    /// Also covers the snapshots, or an undo would bring back an interface without the new parts.
    fn upgrade(&self) -> io::Result<()> {
        let done = self.json::<usize>("steps.json");
        for folder in self.snapshots()?.into_iter().chain([self.root.clone()]) {
            let path = folder.join("init.lua");
            if let Some(text) = fs::read_to_string(&path).ok().and_then(|text| upgraded(&text, done)) {
                write(&path, &text)?;
            }
        }
        Ok(())
    }

    pub fn files(&self) -> io::Result<Files> {
        read(&self.root)
    }

    pub fn put(&self, name: &str, text: &str) -> io::Result<()> {
        if !valid_name(name) {
            return Err(io::Error::other(format!("{name:?} is not an editable file")));
        }
        write(&self.root.join(name), text)
    }

    pub fn remove(&self, name: &str) -> io::Result<()> {
        if !valid_name(name) || name == "init.lua" {
            return Err(io::Error::other(format!("{name:?} cannot be deleted")));
        }
        fs::remove_file(self.root.join(name))
    }

    fn snapshots(&self) -> io::Result<Vec<PathBuf>> {
        let mut found = match fs::read_dir(self.root.join("history")) {
            Ok(entries) => entries.map(|e| e.map(|e| e.path())).collect::<io::Result<Vec<_>>>()?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error),
        };
        found.retain(|path| {
            path.file_name().is_some_and(|n| n.len() == 20 && n.to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        });
        found.sort();
        Ok(found)
    }

    pub fn snapshot(&self) -> io::Result<()> {
        let files = self.files()?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?;
        let directory = self.root.join("history").join(format!("{:020}", now.as_nanos()));
        fs::create_dir_all(&directory)?;
        for (name, text) in &files {
            write(&directory.join(name), text)?;
        }
        let all = self.snapshots()?;
        for old in all.iter().take(all.len().saturating_sub(KEEP)) {
            fs::remove_dir_all(old)?;
        }
        Ok(())
    }

    /// Restores the newest snapshot. Returns false when there is none.
    pub fn undo(&self) -> io::Result<bool> {
        let Some(latest) = self.snapshots()?.pop() else {
            return Ok(false);
        };
        let before = read(&latest)?;
        if !before.contains_key("init.lua") {
            return Err(io::Error::other("the last snapshot is incomplete"));
        }
        self.replace(&before)?;
        fs::remove_dir_all(latest)?;
        Ok(true)
    }

    pub fn replace(&self, files: &Files) -> io::Result<()> {
        for name in self.files()?.keys().filter(|name| !files.contains_key(*name)) {
            fs::remove_file(self.root.join(name))?;
        }
        files.iter().try_for_each(|(name, text)| self.put(name, text))
    }

    fn json<T: serde::de::DeserializeOwned + Default>(&self, name: &str) -> T {
        fs::read_to_string(self.root.join(name))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn usage(&self) -> HashMap<String, u32> {
        self.json("usage.json")
    }

    pub fn save_usage(&self, usage: &HashMap<String, u32>) -> io::Result<()> {
        write(&self.root.join("usage.json"), &serde_json::to_string(usage)?)
    }

    /// An error if the file is damaged, so that it is never replaced by an empty list.
    pub fn bookmarks(&self) -> io::Result<Vec<Bookmark>> {
        match fs::read_to_string(self.root.join("bookmarks.json")) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| io::Error::other(format!("bookmarks.json: {e}"))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    pub fn save_bookmarks(&self, bookmarks: &[Bookmark]) -> io::Result<()> {
        write(&self.root.join("bookmarks.json"), &serde_json::to_string_pretty(bookmarks)?)
    }

    pub fn sessions(&self) -> Vec<Session> {
        self.json("sessions.json")
    }

    pub fn save_sessions(&self, sessions: &[Session]) -> io::Result<()> {
        write(&self.root.join("sessions.json"), &serde_json::to_string(sessions)?)
    }

    pub fn provider(&self) -> Option<crate::accounts::Provider> {
        self.json("agent.json")
    }

    pub fn save_provider(&self, provider: crate::accounts::Provider) -> io::Result<()> {
        write(&self.root.join("agent.json"), &serde_json::to_string(&provider)?)
    }

    /// Approval covers a plugin's exact source, so an edited plugin has to ask again.
    pub fn approved(&self, plugin: &str, source: &str) -> bool {
        self.json::<HashMap<String, String>>("approvals.json").get(plugin).is_some_and(|s| s == source)
    }

    pub fn approve(&self, plugin: &str, source: &str) -> io::Result<()> {
        let mut approvals: HashMap<String, String> = self.json("approvals.json");
        approvals.insert(plugin.into(), source.into());
        write(&self.root.join("approvals.json"), &serde_json::to_string(&approvals)?)
    }
}
