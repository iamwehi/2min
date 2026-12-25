//! Which account powers the agent, and signing in to one through nanocode.
use iced::futures::channel::{mpsc, oneshot};
use iced::futures::{SinkExt, Stream, StreamExt};
use nanocode::antigravity::{Client, SUBSCRIPTION_REDIRECT_URI, SubscriptionLogin, SubscriptionStore};
use nanocode::claude::ClaudeHomeLogin;
use nanocode::claude::subscription::{ClaudeSubscription, ClaudeSubscriptionStatus};
use nanocode::codex::auth::{ChatGptLogin, chatgpt_auth_file, chatgpt_auth_status};
use serde::{Deserialize, Serialize};

use crate::agent::{Error, executor};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Claude,
    Antigravity,
    ChatGpt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credential {
    Login,
    Key,
}

#[derive(Debug, Clone)]
pub enum LoginEvent {
    /// Open this page. With `paste`, the code it shows has to come back through `Login::send`.
    Open { url: String, paste: bool },
    Done,
    Failed(String),
}

pub fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|value| value.trim().to_owned()).filter(|value| !value.is_empty())
}

impl Provider {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Antigravity, Self::ChatGpt];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Antigravity => "Antigravity",
            Self::ChatGpt => "ChatGPT",
        }
    }

    pub fn key_variable(self) -> &'static str {
        match self {
            Self::Claude => "ANTHROPIC_API_KEY",
            Self::Antigravity => "GEMINI_API_KEY",
            Self::ChatGpt => "OPENAI_API_KEY",
        }
    }

    /// Looks for a nanocode login first, then an API key. A Claude Code login does not count: nobody
    /// agreed to 2min using it.
    pub async fn credential(self) -> Option<Credential> {
        let signed_in = match self {
            Self::Claude => match ClaudeSubscription::home() {
                Ok(home) => matches!(home.status().await, Ok(ClaudeSubscriptionStatus::Authenticated { .. })),
                Err(_) => false,
            },
            Self::Antigravity => match SubscriptionStore::locate(None, &env) {
                Ok(store) => store.load().await.is_ok(),
                Err(_) => false,
            },
            Self::ChatGpt => chatgpt_auth_file().is_ok_and(|file| chatgpt_auth_status(file).is_ok()),
        };
        if signed_in {
            return Some(Credential::Login);
        }
        env(self.key_variable()).map(|_| Credential::Key)
    }
}

/// The preferred provider if it still works, otherwise any that does.
pub async fn find(preferred: Option<Provider>) -> Option<Provider> {
    let (sender, found) = oneshot::channel();
    let search = async move {
        let mut result = None;
        for provider in preferred.into_iter().chain(Provider::ALL) {
            if provider.credential().await.is_some() {
                result = Some(provider);
                break;
            }
        }
        let _ = sender.send(result);
    };
    drop(executor().ok()?.spawn(search));
    found.await.ok().flatten()
}

/// A sign-in in progress. Dropping it cancels the sign-in.
pub struct Login {
    pub provider: Provider,
    pub paste: bool,
    codes: mpsc::UnboundedSender<String>,
    _cancel: oneshot::Sender<()>,
}

impl Login {
    pub fn start(provider: Provider) -> (Self, impl Stream<Item = LoginEvent> + Send + 'static) {
        let (codes, pasted) = mpsc::unbounded();
        let (cancel, cancelled) = oneshot::channel::<()>();
        let (mut out, events) = mpsc::channel(4);
        let work = async move {
            let mut progress = out.clone();
            tokio::select! {
                result = sign_in(provider, pasted, &mut progress) => {
                    let last = match result {
                        Ok(()) => LoginEvent::Done,
                        Err(error) => LoginEvent::Failed(error.to_string()),
                    };
                    let _ = out.send(last).await;
                }
                _ = cancelled => {}
            }
        };
        match executor() {
            Ok(executor) => drop(executor.spawn(work)),
            Err(error) => eprintln!("2min: sign-in: {error}"),
        }
        (Self { provider, paste: false, codes, _cancel: cancel }, events)
    }

    pub fn send(&self, code: String) {
        let _ = self.codes.unbounded_send(code);
    }
}

async fn sign_in(
    provider: Provider,
    mut pasted: mpsc::UnboundedReceiver<String>,
    out: &mut mpsc::Sender<LoginEvent>,
) -> Result<(), Error> {
    match provider {
        Provider::Claude => {
            let login = ClaudeHomeLogin::start_with_paste_fallback().await?;
            let (url, paste) = (login.authorization_url().to_owned(), login.requires_paste());
            out.send(LoginEvent::Open { url, paste }).await?;
            match login.complete_with_paste(async move { pasted.next().await }).await? {
                ClaudeSubscriptionStatus::Authenticated { .. } => Ok(()),
                _ => Err("the sign-in did not finish".into()),
            }
        }
        Provider::ChatGpt => {
            let login = ChatGptLogin::start_with_paste_fallback(chatgpt_auth_file()?).await?;
            let (url, paste) = (login.authorization_url().to_owned(), login.requires_paste());
            out.send(LoginEvent::Open { url, paste }).await?;
            login.complete_with_paste(async move { pasted.next().await }).await?;
            Ok(())
        }
        Provider::Antigravity => {
            let login = SubscriptionLogin::new(SUBSCRIPTION_REDIRECT_URI.to_owned())?;
            out.send(LoginEvent::Open { url: login.authorization_url()?, paste: true }).await?;
            let code = pasted.next().await.ok_or("no code was pasted")?;
            let credentials = login.exchange(&code, Client::native_sender()?).await?;
            SubscriptionStore::locate(None, &env)?.save(&credentials).await?;
            Ok(())
        }
    }
}
