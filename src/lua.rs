//! Sandboxed Luau: one VM for the interface and one for each plugin.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mlua::{Function, Lua, LuaSerdeExt, Table, Value, VmState};
use serde::{Deserialize, Serialize};

use crate::node::{Hex, Node};
use crate::sessions::Turn;
use crate::store::Files;

const BUDGET: Duration = Duration::from_millis(250);
const MEMORY: usize = 64 * 1024 * 1024;
const PRELUDE: &str = include_str!("../assets/prelude.lua");

#[derive(Debug, Clone, Default, Serialize)]
pub struct Item {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glyph: Option<String>,
    pub kind: &'static str,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AgentState {
    pub running: bool,
    pub status: String,
    pub reply: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ViewState {
    pub query: String,
    pub results: Vec<Item>,
    pub selected: usize,
    pub mode: &'static str,
    pub agent: AgentState,
    pub dark: bool,
    /// The session being read, which gets the whole window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionState>,
    /// The most the panel can be tall.
    pub height: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionState {
    pub title: String,
    pub turns: Vec<Turn>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlassStyle {
    #[default]
    Regular,
    Clear,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Glass {
    #[serde(default)]
    pub style: GlassStyle,
    #[serde(default = "radius")]
    pub radius: f32,
    #[serde(default)]
    pub tint: Option<Hex>,
}

fn radius() -> f32 {
    26.0
}

impl Default for Glass {
    fn default() -> Self {
        Self { style: GlassStyle::Regular, radius: radius(), tint: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginAction {
    Open(String),
    Copy(String),
    Shell(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginItem {
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: Option<String>,
    pub glyph: Option<String>,
    pub action: PluginAction,
}

struct Vm {
    lua: Lua,
    deadline: Arc<Mutex<Instant>>,
}

impl Vm {
    fn new() -> mlua::Result<Self> {
        let lua = Lua::new();
        lua.set_memory_limit(MEMORY)?;
        let globals = lua.globals();
        for name in ["require", "loadstring", "collectgarbage"] {
            globals.set(name, Value::Nil)?;
        }
        globals.set(
            "url_encode",
            lua.create_function(|_, text: mlua::LuaString| {
                let mut out = String::new();
                for &b in text.as_bytes().iter() {
                    if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                        out.push(char::from(b));
                    } else {
                        out.push_str(&format!("%{b:02X}"));
                    }
                }
                Ok(out)
            })?,
        )?;
        let deadline = Arc::new(Mutex::new(Instant::now() + BUDGET));
        let limit = Arc::clone(&deadline);
        lua.set_interrupt(move |_| {
            if Instant::now() > *limit.lock().unwrap() {
                return Err(mlua::Error::runtime("took too long and was stopped"));
            }
            Ok(VmState::Continue)
        });
        lua.sandbox(true)?;
        Ok(Self { lua, deadline })
    }

    fn arm(&self) {
        *self.deadline.lock().unwrap() = Instant::now() + BUDGET;
    }

    fn eval(&self, name: &str, source: &str) -> mlua::Result<Table> {
        self.arm();
        self.lua
            .load(source)
            .set_name(format!("={name}"))
            .set_mode(mlua::chunk::ChunkMode::Text)
            .eval()
    }
}

pub struct Plugin {
    pub name: String,
    pub source: String,
    vm: Vm,
    search: Function,
}

impl Plugin {
    fn load(name: &str, source: &str) -> mlua::Result<Self> {
        let vm = Vm::new()?;
        let search = vm.eval(name, source)?.get("search")?;
        Ok(Self { name: name.to_owned(), source: source.to_owned(), vm, search })
    }

    pub fn search(&self, query: &str) -> Result<Vec<PluginItem>, String> {
        self.vm.arm();
        let run = || -> mlua::Result<Vec<PluginItem>> {
            match self.search.call::<Value>(query)? {
                Value::Nil => Ok(Vec::new()),
                value => self.vm.lua.from_value(value),
            }
        };
        let mut items = run().map_err(|error| describe(&self.name, &error))?;
        items.truncate(20);
        Ok(items)
    }
}

pub struct Host {
    vm: Vm,
    ui: Table,
    view: Function,
    pub hotkey: String,
    pub width: f32,
    glass: Value,
    pub plugins: Vec<Plugin>,
}

fn describe(name: &str, error: &mlua::Error) -> String {
    let text = error.to_string();
    let text = text.split("\nstack traceback").next().unwrap_or(&text);
    if text.contains(name) { text.to_owned() } else { format!("{name}: {text}") }
}

impl Host {
    /// Loads every file and renders sample states, so a broken interface never replaces a working one.
    pub fn load(files: &Files) -> Result<Self, String> {
        let source = files.get("init.lua").ok_or("init.lua is missing")?;
        let load = || -> mlua::Result<Self> {
            let vm = Vm::new()?;
            let ui = vm.eval("prelude", PRELUDE)?;
            let table = vm.eval("init.lua", source)?;
            Ok(Self {
                view: table.get("view")?,
                hotkey: table.get::<Option<String>>("hotkey")?.unwrap_or_else(|| "super+space".into()),
                width: table.get::<Option<f32>>("width")?.unwrap_or(680.0),
                glass: table.get("glass")?,
                plugins: Vec::new(),
                ui,
                vm,
            })
        };
        let mut host = load().map_err(|error| describe("init.lua", &error))?;
        if !(320.0..=1400.0).contains(&host.width) {
            return Err("init.lua: width must be between 320 and 1400".into());
        }
        host.hotkey
            .parse::<global_hotkey::hotkey::HotKey>()
            .map_err(|error| format!("init.lua: hotkey: {error}"))?;
        for (name, source) in files.iter().filter(|(name, _)| name.starts_with("plugins/")) {
            let plugin = Plugin::load(name, source).map_err(|error| describe(name, &error))?;
            for query in ["", "a", "hello world", "12*3"] {
                plugin.search(query)?;
            }
            host.plugins.push(plugin);
        }
        for state in samples() {
            host.view(&state)?;
        }
        Ok(host)
    }

    pub fn view(&self, state: &ViewState) -> Result<(Node, Glass), String> {
        self.vm.arm();
        let run = || -> mlua::Result<(Node, Glass)> {
            let state = self.vm.lua.to_value(state)?;
            let glass = match &self.glass {
                Value::Function(glass) => glass.call(&state)?,
                fixed => fixed.clone(),
            };
            let glass = match glass {
                Value::Nil => Glass::default(),
                value => self.vm.lua.from_value(value)?,
            };
            let tree: Value = self.view.call((state, &self.ui))?;
            Ok((self.vm.lua.from_value(tree)?, glass))
        };
        let (node, glass) = run().map_err(|error| describe("init.lua", &error))?;
        node.check().map_err(|error| format!("init.lua: {error}"))?;
        if !(0.0..=200.0).contains(&glass.radius) {
            return Err("init.lua: glass.radius must be between 0 and 200".into());
        }
        Ok((node, glass))
    }
}

fn samples() -> Vec<ViewState> {
    let item = |title: &str, kind, icon: bool| Item {
        title: title.into(),
        subtitle: icon.then(|| "/Applications/Example.app".into()),
        icon: icon.then(|| "/Applications/Example.app".into()),
        glyph: (!icon).then(|| "=".into()),
        kind,
    };
    let blank = ViewState {
        query: String::new(),
        results: Vec::new(),
        selected: 1,
        mode: "search",
        agent: AgentState::default(),
        dark: true,
        session: None,
        height: 720.0,
    };
    let many = vec![
        item("Example", "app", true),
        item("notes.txt", "file", true),
        item("42", "calc", false),
        item("Crab", "emoji", false),
        item("Hacker News", "bookmark", false),
        item(&"A very long title ".repeat(12), "plugin", false),
    ];
    let agent = |running, status: &str, reply: &str| ViewState {
        query: "make it blue".into(),
        mode: "agent",
        agent: AgentState { running, status: status.into(), reply: reply.into() },
        ..blank.clone()
    };
    let turn = |prompt: &str, reply: &str| Turn { prompt: prompt.into(), reply: reply.into() };
    let open = |state: ViewState| ViewState {
        query: String::new(),
        session: Some(SessionState {
            title: "make it blue".into(),
            turns: vec![turn("make it blue", "Made it blue."), turn(&"a long request ".repeat(40), "")],
        }),
        ..state
    };
    vec![
        blank.clone(),
        ViewState { dark: false, ..blank.clone() },
        ViewState { query: "ex".into(), results: many.clone(), ..blank.clone() },
        ViewState { query: "ex".into(), results: many, selected: 6, dark: false, ..blank.clone() },
        agent(false, "", ""),
        agent(true, "Editing init.lua", ""),
        agent(false, "", "Made it blue."),
        ViewState {
            results: vec![item("Sign in with Claude", "login", false)],
            ..agent(false, "", "Choose an account for the agent.")
        },
        ViewState {
            query: String::new(),
            results: vec![item("make it blue", "session", false), item("New session", "session", false)],
            ..agent(false, "", "")
        },
        open(agent(true, "Editing init.lua", "")),
        open(agent(false, "", "Undid the last change.")),
    ]
}
