//! The coding agent behind "@": nanocode, limited to tools that edit the user's Lua files.
use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};

use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, Stream};
use nanocode::agent::events::{AgentEventKind, AgentEvents};
use nanocode::antigravity::{AntigravityHarness, AuthMethod, DEFAULT_MODEL, GoogleBuilder, GoogleConfig};
use nanocode::claude::{ClaudeToolReply, ClaudeTools, ToolDefinition, ToolResultContent};
use nanocode::codex::auth::{chatgpt_auth_file, load_chatgpt_auth};
use nanocode::codex::transport::ResponsesTransport;
use nanocode::tool_contract::ToolContext;
use nanocode::tools::ToolExposure;
use nanocode::{
    Agent, Claude, ClaudeClient, Codex, CodexHarness, FunctionHandler, FunctionTool, Model, Nanocode, OpenAi,
    Thinking, Tools,
};
use serde_json::{Value, json};

use crate::accounts::{Credential, Provider, env};
use crate::lua::Host;
use crate::sessions::{Turn, recap};
use crate::store::Store;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
const CLAUDE_MODEL: &str = "claude-sonnet-5-6";
const INSTRUCTIONS: &str = include_str!("../assets/AGENT.md");

#[derive(Debug, Clone)]
pub enum Event {
    Status(String),
    /// Files on disk changed and passed their trial render.
    Changed,
    Done(String),
    Failed(String),
}

/// Edits files on behalf of the agent. The first save of each turn takes the snapshot @undo restores.
pub struct Editor {
    store: Store,
    turn_saved: Mutex<bool>,
    changed: Mutex<Option<mpsc::UnboundedSender<Event>>>,
}

impl Editor {
    pub fn new(store: Store) -> Self {
        Self { store, turn_saved: Mutex::new(false), changed: Mutex::new(None) }
    }

    fn begin(&self, changed: mpsc::UnboundedSender<Event>) {
        *self.turn_saved.lock().unwrap() = false;
        *self.changed.lock().unwrap() = Some(changed);
    }

    pub fn call(&self, tool: &str, input: &Value) -> Result<Value, String> {
        let field = |name: &str| input[name].as_str().ok_or_else(|| format!("{name} must be a string"));
        let mut files = self.store.files().map_err(|e| e.to_string())?;
        if tool == "list_files" {
            return Ok(json!(files.keys().collect::<Vec<_>>()));
        }
        let path = field("path")?;
        if !crate::store::valid_name(path) {
            return Err(format!("{path:?} is not allowed: use init.lua or plugins/<name>.lua"));
        }
        let missing = || format!("{path} does not exist");
        match tool {
            "read_file" => return files.get(path).map(|text| json!(text)).ok_or_else(missing),
            "write_file" => {
                files.insert(path.into(), field("content")?.into());
            }
            "edit_file" => {
                let (old, new) = (field("old_text")?, field("new_text")?);
                let text = files.get(path).ok_or_else(missing)?;
                match text.matches(old).count() {
                    _ if old.is_empty() => return Err("old_text is empty".into()),
                    1 => {}
                    n => return Err(format!("old_text occurs {n} times in {path}, it must occur once")),
                }
                let text = text.replacen(old, new, 1);
                files.insert(path.into(), text);
            }
            "delete_file" => {
                files.remove(path).ok_or_else(missing)?;
            }
            _ => return Err(format!("unknown tool {tool}")),
        }
        Host::load(&files).map_err(|error| format!("not saved, the new version fails to load: {error}"))?;

        let mut saved = self.turn_saved.lock().unwrap();
        let save = || {
            if !*saved {
                self.store.snapshot()?;
            }
            match files.get(path) {
                Some(text) => self.store.put(path, text),
                None => self.store.remove(path),
            }
        };
        save().map_err(|error| error.to_string())?;
        *saved = true;
        if let Some(changed) = &*self.changed.lock().unwrap() {
            let _ = changed.unbounded_send(Event::Changed);
        }
        Ok(json!("saved and applied"))
    }
}

/// The complete list of what the agent can do: name, description and input schema.
fn specs() -> [(&'static str, &'static str, Value); 5] {
    let string = |about: &str| json!({ "type": "string", "description": about });
    let path = || string("init.lua or plugins/<name>.lua");
    [
        ("list_files", "List the interface files.", json!({})),
        ("read_file", "Read one interface file.", json!({ "path": path() })),
        (
            "write_file",
            "Create or replace a file. It is checked first and only saved if it works.",
            json!({ "path": path(), "content": string("The whole file") }),
        ),
        (
            "edit_file",
            "Replace text that occurs exactly once. The result is checked first and only saved if it works.",
            json!({ "path": path(), "old_text": string("Exact text to replace"), "new_text": string("Replacement") }),
        ),
        ("delete_file", "Delete a plugin.", json!({ "path": path() })),
    ]
    .map(|(name, about, properties)| {
        let required: Vec<_> = properties.as_object().into_iter().flat_map(|p| p.keys().cloned()).collect();
        let schema = json!({
            "type": "object", "properties": properties, "required": required, "additionalProperties": false
        });
        (name, about, schema)
    })
}

fn claude_tools(editor: &Arc<Editor>) -> ClaudeTools {
    specs().into_iter().fold(ClaudeTools::new(), |tools, (name, about, schema)| {
        let definition = ToolDefinition {
            name: name.into(),
            description: about.into(),
            input_schema: schema.into(),
            strict: None,
            defer_loading: false,
            cache_control: None,
        };
        let editor = Arc::clone(editor);
        tools.tool_with_context(definition, move |input: Value, _| {
            let editor = Arc::clone(&editor);
            async move {
                editor.call(name, &input).map(|value| {
                    let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
                    ClaudeToolReply::success(ToolResultContent::Text(text))
                })
            }
        })
    })
}

struct Handler(Arc<Editor>);

impl FunctionHandler for Handler {
    fn call<'a>(
        &'a self,
        name: &'a str,
        input: Value,
        _context: ToolContext<'a>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async move { self.0.call(name, &input) })
    }
}

fn host_tools(editor: &Arc<Editor>) -> Result<Tools, Error> {
    let handler: Arc<dyn FunctionHandler> = Arc::new(Handler(Arc::clone(editor)));
    let tools = specs().into_iter().fold(Tools::builder().without_defaults(), |tools, (name, about, schema)| {
        let tool = FunctionTool::new(name, about, schema, Arc::clone(&handler));
        tools.tool_with_exposure(tool, ToolExposure::DirectOnly)
    });
    Ok(tools.build()?)
}

/// Names the Antigravity harness to nanocode, which has no ready-made marker for it.
struct Gemini;

impl nanocode::BackendKind for Gemini {
    type Model = String;

    fn backend_id() -> nanocode::BackendId {
        nanocode::BackendId::new(nanocode::antigravity::FAMILY)
    }

    fn model_id(model: &String) -> &str {
        model
    }
}

struct Session {
    id: u64,
    provider: Provider,
    agent: Agent,
    events: AgentEvents,
    _runtime: Option<Box<dyn Any + Send + Sync>>,
}

async fn connect(id: u64, provider: Provider, editor: &Arc<Editor>) -> Result<Session, Error> {
    let credential = provider.credential().await.ok_or("not signed in, type @login")?;
    let key = || env(provider.key_variable()).ok_or("the API key is gone");
    let builder = || -> Result<_, Error> {
        Ok(Nanocode::builder()
            .tools(host_tools(editor)?)
            .instructions(INSTRUCTIONS)
            .thinking(Thinking::Low)
            .runner_management(false))
    };
    let (agent, events, runtime): (Agent, AgentEvents, Option<Box<dyn Any + Send + Sync>>) = match provider {
        // nanocode's ready-made Claude harness adds web tools, so this one is built from the plain client.
        Provider::Claude => {
            let client = match credential {
                Credential::Login => ClaudeClient::default(),
                Credential::Key => {
                    let base = env("ANTHROPIC_BASE_URL").unwrap_or_else(|| "https://api.anthropic.com".into());
                    ClaudeClient::with_api_key(format!("{}/v1/messages", base.trim_end_matches('/')), key()?)
                }
            };
            let editor = Arc::clone(editor);
            let (agent, events) = Claude::builder(client, CLAUDE_MODEL)
                .tools_factory(move |_| Ok(claude_tools(&editor)))
                .system(INSTRUCTIONS)
                .thinking(Thinking::Low)?
                .build()?;
            (agent, events, None)
        }
        Provider::ChatGpt => {
            let client = match credential {
                Credential::Login => OpenAi::new(load_chatgpt_auth(chatgpt_auth_file()?)?)?,
                Credential::Key => match env("OPENAI_BASE_URL") {
                    Some(base) => OpenAi::builder(key()?)
                        .api_base_url(base.trim_end_matches('/'))
                        .transport(ResponsesTransport::Https)
                        .websocket_warmup(false)
                        .build()?,
                    None => OpenAi::new(key()?)?,
                },
            };
            let harness = CodexHarness::new(client).direct_tools_for(|_| true);
            let runtime = builder()?.openai(harness).build_async().await?;
            let (agent, events) = runtime.spawn().backend::<Codex>().model(Model::Sol).build().await?;
            (agent, events, Some(Box::new(runtime)))
        }
        Provider::Antigravity => {
            let google = GoogleConfig {
                method: Some(match credential {
                    Credential::Login => AuthMethod::Antigravity,
                    Credential::Key => AuthMethod::ApiKey,
                }),
                ..Default::default()
            };
            let harness = AntigravityHarness::new().google(google).direct_tools_for(|_| true);
            let runtime = builder()?.google(harness).build_async().await?;
            let (agent, events) = runtime.spawn().backend::<Gemini>().model(DEFAULT_MODEL.into()).build().await?;
            (agent, events, Some(Box::new(runtime)))
        }
    };
    Ok(Session { id, provider, agent, events, _runtime: runtime })
}

pub fn executor() -> Result<&'static nanocode_executor::Runtime, &'static str> {
    static EXECUTOR: OnceLock<Result<nanocode_executor::Runtime, String>> = OnceLock::new();
    EXECUTOR
        .get_or_init(|| {
            nanocode_executor::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(String::as_str)
}

#[derive(Clone)]
pub struct Assistant {
    editor: Arc<Editor>,
    // Kept between prompts, so "a bit smaller" refers to the last change.
    session: Arc<tokio::sync::Mutex<Option<Session>>>,
    stop: Arc<tokio::sync::Notify>,
}

impl Assistant {
    pub fn new(store: Store) -> Self {
        Self {
            editor: Arc::new(Editor::new(store)),
            session: Arc::default(),
            stop: Arc::default(),
        }
    }

    pub fn stop(&self) {
        self.stop.notify_waiters();
    }

    /// `id` and `earlier` are the session the prompt belongs to and what was said in it before.
    pub fn prompt(
        &self,
        provider: Provider,
        id: u64,
        earlier: Vec<Turn>,
        prompt: String,
    ) -> impl Stream<Item = Event> + Send + 'static {
        let this = self.clone();
        let (mut out, events) = mpsc::channel(64);
        let work = async move {
            let last = match this.turn(provider, id, &earlier, prompt, &mut out).await {
                Ok(reply) => Event::Done(reply),
                Err(error) => {
                    // A failed session may be unusable; the next prompt starts a new one.
                    *this.session.lock().await = None;
                    Event::Failed(error.to_string())
                }
            };
            let _ = out.send(last).await;
        };
        // nanocode has its own executor and does not run on iced's.
        match executor() {
            Ok(executor) => drop(executor.spawn(work)),
            Err(error) => eprintln!("2min: agent executor: {error}"),
        }
        events
    }

    async fn turn(
        &self,
        provider: Provider,
        id: u64,
        earlier: &[Turn],
        prompt: String,
        out: &mut mpsc::Sender<Event>,
    ) -> Result<String, Error> {
        use iced::futures::StreamExt;

        let mut slot = self.session.lock().await;
        let recap = if slot.as_ref().is_none_or(|session| (session.id, session.provider) != (id, provider)) {
            let _ = out.send(Event::Status("Starting the agent…".into())).await;
            *slot = Some(connect(id, provider, &self.editor).await?);
            recap(earlier)
        } else {
            String::new()
        };
        let session = slot.as_mut().ok_or("no session")?;
        let (sender, mut changed) = mpsc::unbounded();
        self.editor.begin(sender);
        let source = self.editor.store.files()?;
        let request = format!(
            "{recap}{prompt}\n\n<files>{}</files>\n<current_init_lua>\n{}\n</current_init_lua>",
            source.keys().cloned().collect::<Vec<_>>().join(", "),
            source.get("init.lua").map_or("", String::as_str),
        );
        let _ = out.send(Event::Status("Thinking…".into())).await;
        let turn = session.agent.prompt(request).await?;
        let control = turn.control();
        let mut result = std::pin::pin!(turn.result());
        let result = loop {
            tokio::select! {
                biased;
                Some(event) = changed.next() => { let _ = out.send(event).await; }
                () = self.stop.notified() => { let _ = control.cancel().await; return Err("Stopped.".into()); }
                Some(event) = session.events.recv() => {
                    if event.kind == AgentEventKind::ToolCall {
                        let payload: Value = serde_json::from_str(event.payload.get()).unwrap_or_default();
                        let status = match payload["tool"].as_str() {
                            Some("read_file" | "list_files") => "Reading the interface…",
                            _ => "Changing the interface…",
                        };
                        let _ = out.send(Event::Status(status.into())).await;
                    }
                }
                result = &mut result => break result?,
            }
        };
        while let Ok(event) = changed.try_recv() {
            let _ = out.send(event).await;
        }
        Ok(result.final_message().trim().to_owned())
    }
}
