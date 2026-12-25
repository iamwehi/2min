//! 2min: a launcher whose interface you can rewrite by asking.
mod accounts;
mod agent;
mod bookmarks;
mod dates;
#[cfg(debug_assertions)]
mod drive;
mod emoji;
mod lua;
mod node;
mod platform;
mod search;
mod sessions;
mod spring;
mod store;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use iced::futures::{SinkExt, StreamExt};
use iced::keyboard::{self, key::Named};
use iced::widget::{column, container, image, mouse_area, operation, scrollable, sensor, space, text};
use iced::{Color, Element, Font, Size, Subscription, Task, Theme, window};

use accounts::{Login, LoginEvent, Provider};
use agent::{Assistant, Event as AgentEvent};
use bookmarks::Bookmark;
use lua::{Glass, AgentState, Host, Item, PluginAction, SessionState, ViewState};
use node::{Action, Node, Press};
use search::App;
use sessions::Sessions;
use spring::{Fade, Spring};
use store::{Files, Store};

pub const SANS: Font = Font::with_name("Helvetica Neue");
const FALLBACK_HOTKEY: &str = "alt+space";
const MAX_HEIGHT: f32 = 720.0;
/// How long typing must pause before the panel shrinks.
const SETTLE: Duration = Duration::from_millis(200);
const MAX_SESSIONS: usize = 6;
const MAX_BOOKMARKS: usize = 4;
const MAX_EMOJI: usize = 10;
/// How the notice after deleting a bookmark starts. It goes away with the next letter.
const DELETED: &str = "Deleted “";
/// Marks an icon that is an emoji and not the path of a file.
const EMOJI: &str = "emoji:";
const MAX_FILES: usize = 4;

#[derive(Debug, Clone)]
enum Message {
    Ui(Action),
    Hotkey,
    Key(Named),
    Undo,
    Unfocused,
    Opened,
    Shown(bool),
    Measured(Size),
    Files(String, Vec<String>),
    /// The installed apps, looked up again each time the panel opens.
    Apps(Vec<App>),
    Agent(AgentEvent),
    /// The account the agent can use, if any.
    Account(Option<Provider>),
    Login(LoginEvent),
    CheckFiles,
    Spotlight(bool),
    Quit,
    /// Loads one more app icon while nothing else happens.
    Warm,
    /// Shrinks the panel if this is still the latest measurement.
    Settle(u32),
    Frame(Instant),
    #[cfg(debug_assertions)]
    Shoot(String),
}

#[derive(Debug, Clone)]
enum Run {
    App(String),
    File(String),
    Copy(String),
    /// Copied too, and counted, so the most used come first.
    Emoji(String),
    Bookmark(bookmarks::Row),
    Plugin { plugin: String, source: String, action: PluginAction },
    Login(Provider),
    /// None starts a new one.
    Session(Option<u64>),
}

#[derive(Debug, Clone)]
enum Approval {
    Plugin { plugin: String, source: String, action: PluginAction },
    Antigravity,
}

struct Launcher {
    window: window::Id,
    visible: bool,
    /// Concealed, and hidden for real once the next frame is drawn.
    closing: bool,
    store: Store,
    host: Host,
    files: Files,
    /// The files as the agent last left them, so only its work is ever rolled back.
    agent_files: Option<Files>,
    assistant: Assistant,
    agent: AgentState,
    apps: Vec<App>,
    usage: HashMap<String, u32>,
    /// "@" switches this on; it is not part of the query.
    asking: bool,
    bookmarks: Vec<Bookmark>,
    /// The bookmark deleted last and its place, for Command-Z.
    deleted: Option<(usize, Bookmark)>,
    sessions: Sessions,
    /// Whether the current session is open for reading, over the whole window.
    opened: bool,
    query: String,
    found: Vec<String>,
    results: Vec<(Item, Run)>,
    selected: usize,
    dark: bool,
    tree: Node,
    /// The glass Lua asks for, the one on screen, and the tint on its way between them.
    glass: Glass,
    placed: Glass,
    tint: Fade,
    icons: HashMap<String, Option<image::Handle>>,
    approval: Option<Approval>,
    /// None until the first check is done.
    account: Option<Option<Provider>>,
    login: Option<Login>,
    /// What was asked before signing in, to run right after.
    waiting: Option<String>,
    notice: Option<String>,
    hotkeys: Option<GlobalHotKeyManager>,
    registered: Vec<HotKey>,
    spotlight: bool,
    /// Height of the glass, and of the content as last measured.
    height: Spring,
    content: f32,
    /// Height with nothing typed, which is how the panel opens.
    resting: f32,
    measured: u32,
    /// Losing focus only counts once the panel had it.
    focused: bool,
    searching: Option<iced::task::Handle>,
    typed: Instant,
}

fn main() -> iced::Result {
    iced::daemon(Launcher::boot, Launcher::update, Launcher::view)
        .title("2min")
        .default_font(SANS)
        .subscription(Launcher::subscription)
        .theme(|state: &Launcher, _| if state.dark { Theme::Dark } else { Theme::Light })
        .style(|state, _| iced::theme::Style {
            background_color: Color::TRANSPARENT,
            text_color: if state.dark { Color::WHITE } else { Color::BLACK },
        })
        .run()
}

impl Launcher {
    fn boot() -> (Self, Task<Message>) {
        let store = Store::open().unwrap_or_else(|error| {
            eprintln!("2min: cannot open the settings folder: {error}");
            std::process::exit(1);
        });
        let mut notice = None;
        let files = store.files().unwrap_or_else(|error| {
            notice = Some(error.to_string());
            store::defaults()
        });
        let host = Host::load(&files).unwrap_or_else(|error| {
            notice = Some(format!("{error}. Using the built-in interface."));
            builtin()
        });
        let hotkeys = GlobalHotKeyManager::new().inspect_err(|e| eprintln!("2min: hotkeys: {e}")).ok();
        let (window, open) = window::open(window::Settings {
            size: Size::new(host.width, MAX_HEIGHT),
            decorations: false,
            transparent: true,
            resizable: false,
            level: window::Level::AlwaysOnTop,
            exit_on_close_request: false,
            ..Default::default()
        });
        let blank = Node::blank_input();
        let sessions = Sessions { list: store.sessions(), current: None };
        let mut state = Self {
            window,
            visible: true,
            closing: false,
            assistant: Assistant::new(store.clone()),
            usage: store.usage(),
            store,
            host,
            files,
            agent_files: None,
            agent: AgentState::default(),
            apps: search::apps(),
            asking: false,
            bookmarks: Vec::new(),
            deleted: None,
            sessions,
            opened: false,
            query: String::new(),
            found: Vec::new(),
            results: Vec::new(),
            selected: 0,
            dark: true,
            tree: blank,
            glass: Glass::default(),
            placed: Glass::default(),
            tint: Fade::new(),
            icons: HashMap::new(),
            approval: None,
            account: None,
            login: None,
            waiting: None,
            notice,
            hotkeys,
            registered: Vec::new(),
            spotlight: platform::spotlight_owns_command_space(),
            height: Spring::new(64.0),
            content: 64.0,
            resting: 64.0,
            measured: 0,
            focused: false,
            searching: None,
            typed: Instant::now(),
        };
        state.register_hotkeys();
        state.load_bookmarks();
        state.rebuild();
        let account = state.check_account();
        (state, Task::batch([open.map(|_| Message::Opened), account]))
    }

    fn register_hotkeys(&mut self) {
        let Some(manager) = &self.hotkeys else { return };
        let _ = manager.unregister_all(&self.registered);
        self.registered.clear();
        let Ok(wanted) = self.host.hotkey.parse::<HotKey>() else { return };
        let taken = self.spotlight && "super+space".parse::<HotKey>().is_ok_and(|k| k == wanted);
        let failed = manager.register(wanted).inspect(|()| self.registered.push(wanted)).err();
        if (taken || failed.is_some())
            && let Ok(fallback) = FALLBACK_HOTKEY.parse::<HotKey>()
        {
            let ok = manager.register(fallback).inspect(|()| self.registered.push(fallback)).is_ok();
            let reach = if ok { "Until then, ⌥Space opens 2min." } else { "⌥Space is taken too." };
            self.notice = Some(if taken {
                format!("Spotlight still uses ⌘Space. Turn it off in System Settings → Keyboard → Keyboard Shortcuts → Spotlight. {reach}")
            } else {
                format!("{} is used by another app. {reach}", self.host.hotkey)
            });
        }
    }

    /// A sign-in code being pasted counts too: it must never reach search or plugins.
    fn agent_mode(&self) -> bool {
        self.asking || self.login.as_ref().is_some_and(|login| login.paste)
    }

    fn enter_agent(&mut self, query: &str) {
        if !self.asking && !self.agent.running {
            self.agent = AgentState::default();
        }
        self.asking = true;
        self.set_query(query.into());
    }

    /// What is typed in agent mode. A leading "@" out of habit does not count.
    fn request(&self) -> &str {
        self.query.trim_start_matches('@').trim()
    }

    fn check_account(&self) -> Task<Message> {
        Task::perform(accounts::find(self.store.provider()), Message::Account)
    }

    /// Whether to offer sign-in: nothing is set up yet, or "login" asks for it.
    fn choosing_account(&self) -> bool {
        let request = self.request();
        let command = matches!(request, "undo" | "stop" | "quit");
        self.asking && self.login.is_none() && !command && (request == "login" || self.account == Some(None))
    }

    fn sign_in(&mut self, provider: Provider) -> Task<Message> {
        let request = self.request();
        self.waiting = (!request.is_empty() && request != "login").then(|| request.to_owned());
        let (login, events) = Login::start(provider);
        self.login = Some(login);
        self.notice = None;
        self.agent = AgentState {
            running: true,
            status: format!("Opening the {} sign-in…", provider.name()),
            ..Default::default()
        };
        self.enter_agent("");
        self.rebuild();
        Task::run(events, Message::Login)
    }

    fn login_event(&mut self, event: LoginEvent) -> Task<Message> {
        // Late events of a cancelled sign-in.
        let Some(login) = &mut self.login else { return Task::none() };
        let provider = login.provider;
        match event {
            LoginEvent::Open { url, paste } => {
                login.paste = paste;
                self.agent.status = if paste {
                    format!("Sign in to {} in your browser, then paste the code here and press ↵.", provider.name())
                } else {
                    format!("Finish signing in to {} in your browser. Type stop to cancel.", provider.name())
                };
                self.rebuild();
                if let Err(error) = open_page(&url) {
                    self.notice = Some(format!("Could not open the browser: {error}"));
                }
                Task::none()
            }
            LoginEvent::Failed(error) => {
                self.login = None;
                self.waiting = None;
                self.agent = AgentState::default();
                self.notice = Some(format!("{} sign-in failed: {error}", provider.name()));
                self.enter_agent("");
                self.rebuild();
                self.show()
            }
            LoginEvent::Done => {
                self.login = None;
                self.account = Some(Some(provider));
                if let Err(error) = self.store.save_provider(provider) {
                    self.notice = Some(error.to_string());
                }
                self.agent = AgentState {
                    reply: format!("Signed in to {}. Describe a change and press ↵.", provider.name()),
                    ..Default::default()
                };
                self.enter_agent("");
                self.rebuild();
                let next = self.waiting.take().map_or_else(Task::none, |request| self.ask(request));
                Task::batch([self.show(), next])
            }
        }
    }

    fn collect(&mut self) {
        self.results.clear();
        let query = self.query.trim().to_owned();
        if self.choosing_account() {
            self.results.extend(Provider::ALL.map(|provider| {
                let subtitle = match provider {
                    Provider::Claude => "Use your Claude plan",
                    Provider::ChatGpt => "Use your ChatGPT plan",
                    Provider::Antigravity => "Use your Google plan · against Google's terms, see the next step",
                };
                let item = Item {
                    title: format!("Sign in with {}", provider.name()),
                    subtitle: Some(subtitle.into()),
                    glyph: Some(provider.name()[..1].into()),
                    kind: "login",
                    ..Default::default()
                };
                (item, Run::Login(provider))
            }));
        }
        if self.asking && query.is_empty() && self.login.is_none() && !self.choosing_account() && self.open_session().is_none() {
            self.collect_sessions();
        }
        if query.is_empty() || self.agent_mode() {
            return;
        }
        if let Some(picks) = emoji::search(&query, &self.usage, MAX_EMOJI)
            && (!picks.is_empty() || emoji::only(&query))
        {
            self.results.extend(picks.into_iter().map(|pick| {
                let item = Item {
                    title: pick.title,
                    subtitle: Some(pick.subtitle),
                    icon: (!pick.kaomoji).then(|| format!("{EMOJI}{}", pick.text)),
                    glyph: Some(if pick.kaomoji { "ツ".into() } else { pick.text.clone() }),
                    kind: if pick.kaomoji { "kaomoji" } else { "emoji" },
                };
                (item, Run::Emoji(pick.text))
            }));
            return;
        }
        if let Some(rows) = bookmarks::command(&query, &self.bookmarks, &self.usage) {
            self.results.extend(rows.into_iter().map(bookmark_row));
            return;
        }
        if let Some(value) = search::calculate(&query) {
            let item = Item {
                title: value.clone(),
                subtitle: Some("Copy result".into()),
                glyph: Some("=".into()),
                kind: "calc",
                ..Default::default()
            };
            self.results.push((item, Run::Copy(value)));
        } else if let Some(rows) = dates::calculate(&query, dates::now()) {
            self.results.extend(rows.into_iter().map(|(value, subtitle)| {
                let item = Item {
                    title: value.clone(),
                    subtitle: Some(subtitle),
                    glyph: Some("=".into()),
                    kind: "calc",
                    ..Default::default()
                };
                (item, Run::Copy(value))
            }));
        }
        let mut ranked = Vec::new();
        for (score, app) in search::match_apps(&self.apps, &query, &self.usage, 5) {
            let item = Item {
                title: app.name,
                subtitle: Some("Application".into()),
                icon: Some(app.path.clone()),
                kind: "app",
                ..Default::default()
            };
            ranked.push((score, (item, Run::App(app.path))));
        }
        let marks = bookmarks::find(&self.bookmarks, &query, &self.usage).into_iter().take(MAX_BOOKMARKS);
        ranked.extend(marks.map(|(score, mark)| (score, bookmark_row(bookmarks::Row::Open(mark.clone())))));
        ranked.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        self.results.extend(ranked.into_iter().map(|(_, row)| row));
        for plugin in &self.host.plugins {
            match plugin.search(&query) {
                Ok(items) => self.results.extend(items.into_iter().take(5).map(|item| {
                    let run = Run::Plugin {
                        plugin: plugin.name.clone(),
                        source: plugin.source.clone(),
                        action: item.action,
                    };
                    let item = Item {
                        title: item.title,
                        subtitle: item.subtitle,
                        icon: item.icon,
                        glyph: item.glyph,
                        kind: "plugin",
                    };
                    (item, run)
                })),
                Err(error) => self.notice = Some(error),
            }
        }
        // Last, because they arrive late and must not move rows that are already on screen.
        let home = std::env::var("HOME").unwrap_or_default();
        for path in &self.found {
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
            let item = Item {
                title: name.into(),
                subtitle: Some(match folder.strip_prefix(&home) {
                    Some(rest) => format!("~{rest}"),
                    None => folder.into(),
                }),
                icon: Some(path.clone()),
                kind: "file",
                ..Default::default()
            };
            self.results.push((item, Run::File(path.clone())));
        }
    }

    fn open_session(&self) -> Option<&sessions::Session> {
        let reading = self.opened && self.asking && self.login.is_none() && !self.choosing_account();
        reading.then(|| self.sessions.list.iter().find(|session| Some(session.id) == self.sessions.current)).flatten()
    }

    /// The current session first, then the others by last use. While the agent works, only its session.
    fn collect_sessions(&mut self) {
        let current = self.sessions.current;
        let mut list: Vec<_> = self.sessions.list.iter().collect();
        list.sort_by_key(|session| Some(session.id) != current);
        list.retain(|session| !self.agent.running || Some(session.id) == current);
        let rows = list.into_iter().take(MAX_SESSIONS).map(|session| {
            let active = Some(session.id) == current;
            let state = match session.reply() {
                _ if active && self.agent.running => "Working…",
                "" => "Not finished",
                reply => reply,
            };
            let label = if active { "Current".to_owned() } else { session.age() };
            let item = Item {
                title: session.title().to_owned(),
                subtitle: Some(format!("{label} · {state}")),
                glyph: Some(if active { "●" } else { "○" }.into()),
                kind: "session",
                ..Default::default()
            };
            (item, Run::Session(Some(session.id)))
        });
        self.results.extend(rows);
        if current.is_some() && !self.agent.running {
            let item = Item {
                title: "New session".into(),
                subtitle: Some("Start fresh, without what was said before".into()),
                glyph: Some("+".into()),
                kind: "session",
                ..Default::default()
            };
            self.results.push((item, Run::Session(None)));
        }
    }

    /// Also picks up what was edited by hand.
    fn load_bookmarks(&mut self) {
        match self.store.bookmarks() {
            Ok(list) => {
                self.bookmarks = list;
                if self.notice.as_ref().is_some_and(|notice| notice.starts_with("bookmarks.json")) {
                    self.notice = None;
                }
            }
            Err(error) => self.notice = Some(error.to_string()),
        }
    }

    /// Changes the list as it is on disk. Returns whether that worked.
    fn change_bookmarks(&mut self, change: impl FnOnce(&mut Vec<Bookmark>)) -> bool {
        let saved = self.store.bookmarks().and_then(|mut list| {
            change(&mut list);
            self.store.save_bookmarks(&list)?;
            Ok(list)
        });
        match saved {
            Ok(list) => {
                self.bookmarks = list;
                true
            }
            Err(error) => {
                self.notice = Some(format!("Could not save the bookmarks: {error}"));
                false
            }
        }
    }

    fn run_bookmark(&mut self, row: bookmarks::Row) -> Task<Message> {
        use bookmarks::{Row, same};
        let query = match row {
            Row::Open(mark) => {
                self.count(&mark.url);
                return self.act(PluginAction::Open(mark.url));
            }
            Row::Delete(mark) => {
                let mut deleted = None;
                let saved = self.change_bookmarks(|list| {
                    deleted = list.iter().position(|other| same(&other.url, &mark.url)).map(|at| (at, list.remove(at)));
                });
                if saved {
                    self.notice = Some(format!("{DELETED}{}”. ⌘Z brings it back.", mark.title));
                    self.deleted = deleted;
                }
                self.rebuild();
                return Task::none();
            }
            Row::Add(mark) | Row::Rename(mark) => {
                // The new bookmark in the list is the confirmation.
                let query = format!("bm {}", mark.title);
                let saved = self.change_bookmarks(|list| match list.iter_mut().find(|old| same(&old.url, &mark.url)) {
                    Some(old) => old.title = mark.title,
                    None => list.push(mark),
                });
                if !saved {
                    return Task::none();
                }
                query
            }
            Row::Hint => "bm ".into(),
        };
        self.set_query(query);
        self.rebuild();
        operation::focus(node::INPUT).chain(operation::move_cursor_to_end(node::INPUT))
    }

    fn restore_bookmark(&mut self) {
        let Some((at, mark)) = self.deleted.take() else { return };
        let again = mark.clone();
        let saved = self.change_bookmarks(|list| {
            if !list.iter().any(|other| bookmarks::same(&other.url, &mark.url)) {
                list.insert(at.min(list.len()), mark);
            }
        });
        if saved {
            self.notice = None;
        } else {
            self.deleted = Some((at, again));
        }
        self.rebuild();
    }

    fn save_sessions(&mut self) {
        if let Err(error) = self.store.save_sessions(&self.sessions.list) {
            self.notice = Some(format!("Could not save the session: {error}"));
        }
    }

    /// Asks Lua for the tree again. An error after an agent change undoes that change.
    fn rebuild(&mut self) {
        self.collect();
        self.selected = self.selected.min(self.results.len().saturating_sub(1));
        let mut agent = self.agent.clone();
        if self.choosing_account() && !agent.running {
            agent.reply = "Choose an account for the agent.".into();
        }
        let state = ViewState {
            query: self.query.clone(),
            results: self.results.iter().map(|(item, _)| item.clone()).collect(),
            selected: self.selected + 1,
            mode: if self.agent_mode() { "agent" } else { "search" },
            agent,
            dark: self.dark,
            session: self.open_session().map(|session| SessionState {
                title: session.title().to_owned(),
                turns: session.turns.clone(),
            }),
            // A notice is drawn below the interface and needs some of the space.
            height: if self.notice.is_some() { MAX_HEIGHT - 64.0 } else { MAX_HEIGHT },
        };
        (self.tree, self.glass) = match self.host.view(&state) {
            Ok(view) => view,
            Err(error) => {
                let agents = self.agent_files.as_ref() == Some(&self.files);
                let undone = agents && !self.agent.running && self.store.undo().unwrap_or(false);
                self.agent_files = None;
                let restored = undone
                    .then(|| self.store.files().ok())
                    .flatten()
                    .and_then(|files| Host::load(&files).ok().map(|host| (files, host)));
                self.notice = Some(if restored.is_some() {
                    format!("Undid the last change: {error}")
                } else {
                    format!("{error}. Using the built-in interface until it is fixed.")
                });
                match restored {
                    Some((files, host)) => (self.files, self.host) = (files, host),
                    None => self.host = builtin(),
                }
                self.host.view(&state).unwrap_or_else(|_| (Node::blank_input(), Glass::default()))
            }
        };
        self.tint.target(self.glass.tint.map(|hex| hex.0));
        let mut wanted = Vec::new();
        self.tree.icons(&mut wanted);
        for path in wanted {
            if !self.icons.contains_key(path) {
                self.icons.insert(path.to_owned(), load_icon(path));
            }
        }
    }

    /// Picks up changed files, whoever changed them. A version that fails to load leaves the current one running.
    fn reload(&mut self) -> Task<Message> {
        let files = match self.store.files() {
            Ok(files) if files != self.files => files,
            Ok(_) => return Task::none(),
            Err(error) => {
                self.notice = Some(error.to_string());
                return Task::none();
            }
        };
        self.files = files;
        match Host::load(&self.files) {
            Ok(host) => {
                let rebind = host.hotkey != self.host.hotkey;
                self.host = host;
                self.notice = None;
                if rebind {
                    self.register_hotkeys();
                }
            }
            Err(error) => self.notice = Some(format!("Not applied: {error}")),
        }
        self.rebuild();
        self.refit()
    }

    /// Matches the window and its material to the current settings.
    fn refit(&mut self) -> Task<Message> {
        let (size, glass, height) = (Size::new(self.host.width, MAX_HEIGHT), self.current_glass(), self.height.value);
        self.placed = glass;
        window::run(self.window, move |w| {
            platform::resize(w, size);
            platform::glass(w, glass, height);
        })
        .discard()
    }

    fn fit(&mut self) -> Task<Message> {
        if (self.content - self.height.target).abs() < 0.5 {
            return Task::none();
        }
        #[cfg(debug_assertions)]
        drive::trace(|| format!("glass {} -> {}", self.height.value, self.content));
        self.height.target = self.content;
        if !self.focused || platform::reduce_motion() {
            self.height.snap();
            return self.place();
        }
        // From here the frames subscription moves it.
        Task::none()
    }

    /// The wanted glass with the tint as far as it has faded.
    fn current_glass(&self) -> Glass {
        Glass { tint: self.tint.value().map(node::Hex), ..self.glass }
    }

    fn reshaped(&self) -> bool {
        (self.glass.style, self.glass.radius) != (self.placed.style, self.placed.radius)
    }

    fn place(&mut self) -> Task<Message> {
        let (height, glass, before) = (self.height.value, self.current_glass(), self.placed);
        let rebuild = self.reshaped();
        self.placed = glass;
        window::run(self.window, move |w| {
            if rebuild {
                return platform::glass(w, glass, height);
            }
            if glass.tint != before.tint {
                platform::tint(glass.tint.map(|hex| hex.0));
            }
            platform::fit(w, height);
        })
        .discard()
    }

    fn undo(&mut self) -> Task<Message> {
        if self.agent.running {
            self.agent.reply = "Wait for the current change, or type stop.".into();
            return Task::none();
        }
        self.agent_files = None;
        self.agent.reply = match self.store.undo() {
            Ok(true) => "Undid the last change.".into(),
            Ok(false) => "Nothing to undo.".into(),
            Err(error) => error.to_string(),
        };
        let task = self.reload();
        self.rebuild();
        task
    }

    fn show(&mut self) -> Task<Message> {
        self.visible = true;
        self.closing = false;
        window::run(self.window, platform::show).map(Message::Shown)
    }

    fn hide(&mut self) -> Task<Message> {
        self.visible = false;
        self.closing = true;
        self.focused = false;
        self.approval = None;
        // Nobody is watching a fade now, and the panel must not open in the color of the last mode.
        self.tint.snap();
        // Hiding a window with a frame in flight can make the next one wait a second for a buffer.
        window::run(self.window, platform::conceal).discard().chain(self.place())
    }

    fn finish(&mut self) -> Task<Message> {
        self.asking = false;
        self.opened = false;
        self.set_query(String::new());
        self.rebuild();
        let hide = self.hide();
        // While hidden, so it opens at its resting size instead of shrinking in view.
        self.height = Spring::new(self.resting);
        self.content = self.resting;
        self.measured = self.measured.wrapping_add(1);
        hide.chain(self.place())
    }

    fn set_query(&mut self, query: String) {
        self.query = query;
        if self.notice.as_ref().is_some_and(|notice| notice.starts_with(DELETED)) {
            self.notice = None;
        }
        self.selected = 0;
        self.typed = Instant::now();
        // Files that still match stay in place until the new search answers.
        let needle = self.query.trim().to_lowercase();
        let keep = needle.chars().count() >= 3;
        self.found.retain(|path| keep && file_name(path).to_lowercase().contains(&needle));
    }

    fn submit(&mut self) -> Task<Message> {
        match self.approval.take() {
            Some(Approval::Antigravity) => return self.sign_in(Provider::Antigravity),
            Some(Approval::Plugin { plugin, source, action }) => {
                if let Err(error) = self.store.approve(&plugin, &source) {
                    self.notice = Some(error.to_string());
                    return Task::none();
                }
                return self.act(action);
            }
            None => {}
        }
        if let Some(login) = &self.login
            && self.agent_mode()
        {
            let code = self.request().to_owned();
            match code.as_str() {
                "" => return Task::none(),
                "stop" | "quit" | "undo" => {}
                _ => {
                    login.send(code);
                    self.agent.status = "Checking the code…".into();
                    self.enter_agent("");
                    self.rebuild();
                    return Task::none();
                }
            }
        }
        if self.choosing_account() {
            return self.run(self.selected);
        }
        let request = self.request().to_owned();
        if self.asking && !request.is_empty() {
            return self.ask(request);
        }
        self.run(self.selected)
    }

    fn ask(&mut self, request: String) -> Task<Message> {
        match request.as_str() {
            "undo" => {
                self.enter_agent("");
                return self.undo();
            }
            "stop" => {
                self.assistant.stop();
                if self.login.take().is_some() {
                    self.waiting = None;
                    self.agent = AgentState { reply: "Sign-in cancelled.".into(), ..Default::default() };
                }
                self.enter_agent("");
                self.rebuild();
                return Task::none();
            }
            "quit" => return iced::exit(),
            _ if self.agent.running => return Task::none(),
            _ => {}
        }
        // Still being looked up right after launch.
        let Some(Some(provider)) = self.account else {
            self.waiting = Some(request);
            return self.check_account();
        };
        self.agent = AgentState { running: true, status: "Thinking…".into(), reply: String::new() };
        self.notice = None;
        let (id, earlier) = self.sessions.begin(&request);
        self.save_sessions();
        self.enter_agent("");
        self.rebuild();
        // To the newest message, for someone who had scrolled up.
        let end = operation::scroll_to(node::TRANSCRIPT, scrollable::AbsoluteOffset { x: 0.0, y: 0.0 });
        Task::batch([end, Task::run(self.assistant.prompt(provider, id, earlier, request), Message::Agent)])
    }

    /// Remembers a use, which moves it up in later searches.
    fn count(&mut self, key: &str) {
        *self.usage.entry(key.to_owned()).or_default() += 1;
        if let Err(error) = self.store.save_usage(&self.usage) {
            eprintln!("2min: usage: {error}");
        }
    }

    fn run(&mut self, index: usize) -> Task<Message> {
        let Some((_, run)) = self.results.get(index).cloned() else { return Task::none() };
        match run {
            Run::App(path) => {
                self.count(&path);
                self.act(PluginAction::Open(path))
            }
            Run::Emoji(text) => {
                self.count(&text);
                self.act(PluginAction::Copy(text))
            }
            Run::Bookmark(row) => self.run_bookmark(row),
            Run::File(path) => self.act(PluginAction::Open(path)),
            Run::Copy(value) => self.act(PluginAction::Copy(value)),
            Run::Plugin { plugin, source, action } => {
                let free = match &action {
                    PluginAction::Copy(_) => true,
                    PluginAction::Open(target) => target.starts_with("https://") || target.starts_with("http://"),
                    PluginAction::Shell(_) => false,
                };
                if free || self.store.approved(&plugin, &source) {
                    return self.act(action);
                }
                self.approval = Some(Approval::Plugin { plugin, source, action });
                Task::none()
            }
            Run::Login(Provider::Antigravity) => {
                self.approval = Some(Approval::Antigravity);
                Task::none()
            }
            Run::Login(provider) => self.sign_in(provider),
            // Only the working session is listed then, so it can just be opened.
            Run::Session(id) if self.agent.running => {
                self.opened = id.is_some();
                self.rebuild();
                Task::none()
            }
            Run::Session(id) => {
                self.sessions.current = id;
                self.opened = id.is_some();
                let session = self.sessions.list.iter().find(|session| Some(session.id) == id);
                self.agent.reply = match session {
                    Some(session) => format!("Continuing “{}”. What next?", session.title()),
                    None => "New session. What should change?".into(),
                };
                self.selected = 0;
                self.rebuild();
                operation::focus(node::INPUT)
            }
        }
    }

    fn act(&mut self, action: PluginAction) -> Task<Message> {
        let spawned = match action {
            PluginAction::Copy(value) => return Task::batch([iced::clipboard::write(value), self.finish()]),
            // "--" is not supported by open, so a leading dash must not reach it.
            PluginAction::Open(target) if target.starts_with('-') => Err(std::io::Error::other("invalid target")),
            PluginAction::Open(target) => std::process::Command::new("/usr/bin/open").arg(target).spawn(),
            PluginAction::Shell(line) => std::process::Command::new("/bin/zsh").args(["-lc", &line]).spawn(),
        };
        match spawned {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
                self.finish()
            }
            Err(error) => {
                self.notice = Some(error.to_string());
                Task::none()
            }
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        #[cfg(debug_assertions)]
        let _trace = drive::Trace::start(&message);
        match message {
            Message::Opened => {
                let (glass, height) = (self.current_glass(), self.height.value);
                self.placed = glass;
                let setup = window::run(self.window, move |w| {
                    platform::setup(w);
                    platform::glass(w, glass, height);
                });
                Task::batch([setup.discard().chain(self.show()), Task::done(Message::Warm)])
            }
            Message::Hotkey if self.visible => self.hide(),
            Message::Hotkey => {
                let check = if self.spotlight {
                    Task::future(async {
                        let taken = tokio::task::spawn_blocking(platform::spotlight_owns_command_space).await;
                        Message::Spotlight(taken.unwrap_or(true))
                    })
                } else {
                    Task::none()
                };
                self.load_bookmarks();
                let apps = Task::future(tokio::task::spawn_blocking(search::apps))
                    .then(|found| found.map_or_else(|_| Task::none(), |apps| Task::done(Message::Apps(apps))));
                Task::batch([self.reload(), self.show(), self.check_account(), check, apps])
            }
            Message::Spotlight(taken) => {
                if !taken && self.spotlight {
                    self.spotlight = false;
                    self.notice = None;
                    self.register_hotkeys();
                }
                Task::none()
            }
            Message::Shown(dark) => {
                self.dark = dark;
                self.focused = true;
                self.rebuild();
                operation::focus(node::INPUT).chain(operation::move_cursor_to_end(node::INPUT))
            }
            Message::Unfocused if std::env::var_os("TWOMIN_STAY").is_some() => Task::none(),
            Message::Unfocused if self.visible && self.focused => self.hide(),
            Message::Unfocused => Task::none(),
            Message::Key(Named::Escape) if self.approval.take().is_some() => operation::focus(node::INPUT),
            Message::Key(Named::Escape) if self.open_session().is_some() => {
                self.opened = false;
                self.rebuild();
                Task::none()
            }
            Message::Key(Named::Escape) => self.finish(),
            Message::Key(Named::Enter) => self.submit(),
            Message::Key(key @ (Named::ArrowDown | Named::ArrowUp))
                if self.approval.is_none() && self.open_session().is_some() =>
            {
                // Counted from the end, where the transcript is anchored.
                let y = if key == Named::ArrowUp { 80.0 } else { -80.0 };
                operation::scroll_by(node::TRANSCRIPT, scrollable::AbsoluteOffset { x: 0.0, y })
            }
            Message::Key(key @ (Named::ArrowDown | Named::ArrowUp)) if self.approval.is_none() => {
                let count = self.results.len().max(1);
                let step = if key == Named::ArrowDown { 1 } else { count - 1 };
                self.selected = (self.selected + step) % count;
                self.rebuild();
                Task::none()
            }
            Message::Key(_) => Task::none(),
            Message::Undo if self.agent_mode() => self.undo(),
            Message::Undo => {
                self.restore_bookmark();
                Task::none()
            }
            Message::Ui(Action::Query(query)) => {
                self.searching = None;
                if self.asking && query.is_empty() && self.query.is_empty() {
                    // Backspace with nothing left to delete: one step back.
                    self.asking = std::mem::take(&mut self.opened);
                    self.set_query(query);
                } else if self.asking || query.starts_with('@') {
                    // Always stripped: with fast typing, the field can still hold the "@" for one more letter.
                    self.enter_agent(query.trim_start_matches('@'));
                } else {
                    self.set_query(query);
                }
                self.rebuild();
                let query = self.query.trim().to_owned();
                if self.agent_mode() || query.chars().count() < 3 || emoji::only(&query) {
                    return Task::none();
                }
                let (search, handle) = Task::perform(search::files(query.clone(), MAX_FILES), move |found| {
                    Message::Files(query, found)
                })
                .abortable();
                self.searching = Some(handle.abort_on_drop());
                search
            }
            Message::Ui(Action::Press(Press::Run(index))) => self.run(index.saturating_sub(1)),
            Message::Ui(Action::Press(Press::Query(query))) => {
                match query.strip_prefix('@') {
                    Some(request) => self.enter_agent(request),
                    None => {
                        self.asking = false;
                        self.set_query(query);
                    }
                }
                self.rebuild();
                operation::focus(node::INPUT).chain(operation::move_cursor_to_end(node::INPUT))
            }
            Message::Apps(apps) if apps == self.apps => Task::none(),
            Message::Apps(apps) => {
                // An app that came or went may have left an old icon, or none, under its path.
                for app in self.apps.iter().filter(|app| !apps.contains(app)).chain(apps.iter().filter(|app| !self.apps.contains(app))) {
                    self.icons.remove(&app.path);
                }
                self.apps = apps;
                self.rebuild();
                Task::done(Message::Warm)
            }
            Message::Files(query, found) => {
                if query != self.query.trim() {
                    return Task::none();
                }
                // One icon per message, so letters typed meanwhile are not held up.
                if let Some(path) = found.iter().find(|path| !self.icons.contains_key(*path)).cloned() {
                    let icon = load_icon(&path);
                    self.icons.insert(path, icon);
                    return Task::done(Message::Files(query, found));
                }
                {
                    let before = self.found.len();
                    for path in found {
                        if self.found.len() < MAX_FILES && !self.found.contains(&path) {
                            self.found.push(path);
                        }
                    }
                    if self.found.len() != before {
                        self.rebuild();
                    }
                }
                Task::none()
            }
            Message::Measured(size) => {
                let height = size.height.ceil().clamp(24.0, MAX_HEIGHT);
                self.content = height;
                self.measured = self.measured.wrapping_add(1);
                if self.query.is_empty() && !self.agent_mode() {
                    self.resting = height;
                }
                if height >= self.height.target {
                    return self.fit();
                }
                let measured = self.measured;
                Task::perform(tokio::time::sleep(SETTLE), move |()| Message::Settle(measured))
            }
            Message::Settle(measured) if measured == self.measured => self.fit(),
            Message::Settle(_) => Task::none(),
            Message::Frame(_) if self.closing => {
                self.closing = false;
                window::run(self.window, platform::hide).discard()
            }
            Message::Frame(now) => {
                self.height.tick(now);
                self.tint.tick(now);
                if self.tint.moving() && platform::reduce_motion() {
                    self.tint.snap();
                }
                #[cfg(debug_assertions)]
                drive::trace(|| format!("height {:.1} tint {:?}", self.height.value, self.tint.value().map(|c| c.a)));
                self.place()
            }
            Message::Warm => {
                let idle = self.typed.elapsed() > Duration::from_millis(400);
                let next = self.apps.iter().find(|app| !self.icons.contains_key(&app.path));
                let Some(path) = next.map(|app| app.path.clone()) else { return Task::none() };
                if idle {
                    let icon = load_icon(&path);
                    self.icons.insert(path, icon);
                }
                let pause = Duration::from_millis(if idle { 10 } else { 200 });
                Task::perform(tokio::time::sleep(pause), |()| Message::Warm)
            }
            Message::Agent(event) => {
                let mut task = Task::none();
                match event {
                    AgentEvent::Status(status) => self.agent.status = status,
                    AgentEvent::Changed => {
                        task = self.reload();
                        self.agent_files = Some(self.files.clone());
                    }
                    AgentEvent::Done(reply) => {
                        self.sessions.finish(&reply);
                        self.save_sessions();
                        self.agent = AgentState { reply, ..Default::default() };
                    }
                    AgentEvent::Failed(error) => {
                        self.agent = AgentState::default();
                        self.notice = Some(format!("Agent: {error}  (type login to switch accounts)"));
                    }
                }
                self.rebuild();
                task
            }
            Message::Account(found) => {
                self.account = Some(found);
                let request = if self.login.is_none() { self.waiting.take() } else { None };
                match (found, request) {
                    (Some(_), Some(request)) => return self.ask(request),
                    // Back into the input, where it waits for the sign-in choice.
                    (None, Some(request)) => self.enter_agent(&request),
                    _ => {}
                }
                self.rebuild();
                Task::none()
            }
            Message::Login(event) => self.login_event(event),
            Message::CheckFiles => self.reload(),
            Message::Quit => iced::exit(),
            #[cfg(debug_assertions)]
            Message::Shoot(path) => {
                eprintln!(
                    "drive: visible {} height {} results {:?} notice {:?} agent {:?} approval {:?}",
                    self.visible,
                    self.height.value,
                    self.results.iter().map(|(item, _)| item.title.as_str()).collect::<Vec<_>>(),
                    self.notice,
                    self.agent,
                    self.approval,
                );
                window::screenshot(self.window).map(move |shot| drive::save(&path, &shot)).discard()
            }
        }
    }

    fn view(&self, _window: window::Id) -> Element<'_, Message> {
        let content: Element<'_, Message> = match &self.approval {
            // Drawn here and not by Lua, so no edited interface can disguise what is being approved.
            Some(Approval::Antigravity) => column![
                text("Sign in with Antigravity?").size(17),
                text("Google's terms prohibit using an Antigravity login in other apps, and Google can suspend your account for it. Setting GEMINI_API_KEY is the permitted way to use Gemini here.").size(13),
                text("↵ accepts the risk and continues.   esc cancels.").size(12),
            ]
            .spacing(10)
            .padding(20)
            .into(),
            Some(Approval::Plugin { plugin, action, .. }) => {
                let (verb, target) = match action {
                    PluginAction::Shell(line) => ("run this command", line),
                    PluginAction::Open(target) | PluginAction::Copy(target) => ("open this", target),
                };
                column![
                    text(format!("Allow {plugin} to {verb}?")).size(17),
                    text(target).size(13).font(Font::with_name("Menlo")),
                    text("↵ allows this plugin until its code changes.   esc cancels.").size(12),
                ]
                .spacing(10)
                .padding(20)
                .into()
            }
            None => {
                let cx = node::Context { query: &self.query, icons: &self.icons };
                node::render(&self.tree, &cx, false).map(Message::Ui)
            }
        };
        let notice: Element<'_, Message> = match &self.notice {
            Some(notice) => container(text(notice).size(12).color(Color::from_rgb8(255, 149, 0)))
                .padding([0, 22])
                .padding(iced::Padding { top: 0.0, right: 22.0, bottom: 12.0, left: 22.0 })
                .into(),
            None => space().into(),
        };
        // Inside a scrollable the content takes its natural height, which then sizes the window.
        let body = sensor(column![content, notice].width(self.host.width))
            .on_show(Message::Measured)
            .on_resize(Message::Measured);
        // The fixed height goes on a container around it: on the scrollable it would also be the least
        // height the content can report, and the panel could never shrink.
        let body = scrollable(body)
            .direction(scrollable::Direction::Vertical(scrollable::Scrollbar::hidden()))
            .width(iced::Fill);
        let panel = container(body).height(self.height.value).clip(true);
        // The window reaches below the glass; a click there is a click outside the panel.
        let outside = mouse_area(space().width(iced::Fill).height(iced::Fill)).on_press(Message::Key(Named::Escape));
        column![panel, outside].into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let events = iced::event::listen_with(|event, _, _| match event {
            iced::Event::Window(window::Event::Unfocused) => Some(Message::Unfocused),
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, repeat, .. }) => match key.as_ref() {
                // The only path for Enter, and never a repeat: holding it must not accept the approval it opened.
                keyboard::Key::Named(Named::Enter) => (!repeat).then_some(Message::Key(Named::Enter)),
                keyboard::Key::Named(
                    key @ (Named::Escape | Named::ArrowDown | Named::ArrowUp),
                ) => Some(Message::Key(key)),
                keyboard::Key::Character("z") if modifiers.command() => Some(Message::Undo),
                keyboard::Key::Character("q") if modifiers.command() => Some(Message::Quit),
                _ => None,
            },
            _ => None,
        });
        let watch = if self.visible {
            iced::time::every(Duration::from_millis(700)).map(|_| Message::CheckFiles)
        } else {
            Subscription::none()
        };
        let moving = self.height.moving() || self.tint.moving() || self.reshaped();
        let frames = if self.closing || (self.visible && moving) {
            window::frames().map(Message::Frame)
        } else {
            Subscription::none()
        };
        let all = [events, watch, frames, Subscription::run(hotkeys)];
        #[cfg(debug_assertions)]
        let all = all.into_iter().chain([Subscription::run(drive::steps)]);
        Subscription::batch(all)
    }
}

fn open_page(url: &str) -> std::io::Result<()> {
    if !url.starts_with("https://") {
        return Err(std::io::Error::other("unexpected address"));
    }
    #[cfg(debug_assertions)]
    if std::env::var_os("TWOMIN_DRIVE").is_some() {
        eprintln!("drive: would open {}", url.split('?').next().unwrap_or_default());
        return Ok(());
    }
    let mut child = std::process::Command::new("/usr/bin/open").arg(url).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn bookmark_row(row: bookmarks::Row) -> (Item, Run) {
    use bookmarks::Row;
    let (glyph, title, subtitle) = match &row {
        Row::Open(mark) => ("★", mark.title.clone(), bookmarks::short(&mark.url).to_owned()),
        Row::Add(mark) => ("+", format!("Add bookmark “{}”", mark.title), mark.url.clone()),
        Row::Rename(mark) => ("+", format!("Rename bookmark to “{}”", mark.title), mark.url.clone()),
        Row::Delete(mark) => ("−", format!("Delete “{}”", mark.title), mark.url.clone()),
        Row::Hint => ("+", "Add a bookmark".into(), "Type its address, then a name: bm github.com code".into()),
    };
    let item = Item { title, subtitle: Some(subtitle), glyph: Some(glyph.into()), kind: "bookmark", ..Default::default() };
    (item, Run::Bookmark(row))
}

fn load_icon(path: &str) -> Option<image::Handle> {
    let side = u32::try_from(platform::ICON).ok()?;
    let pixels = match path.strip_prefix(EMOJI) {
        Some(emoji) => platform::emoji(emoji),
        None => platform::icon(path),
    };
    pixels.map(|pixels| image::Handle::from_rgba(side, side, pixels))
}

fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

fn builtin() -> Host {
    Host::load(&store::defaults()).expect("the built-in interface loads, as its test checks")
}

fn hotkeys() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(8, async |mut out| {
        let (sender, mut pressed) = iced::futures::channel::mpsc::unbounded();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                let _ = sender.unbounded_send(());
            }
        }));
        while pressed.next().await.is_some() {
            let _ = out.send(Message::Hotkey).await;
        }
    })
}

#[cfg(test)]
mod tests;
