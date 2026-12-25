//! Past conversations with the agent, so any of them can be continued.
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const KEEP: usize = 50;
const TURNS: usize = 40;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub prompt: String,
    /// Empty until the agent finishes, and for good if it was stopped or failed.
    pub reply: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: u64,
    /// Seconds since 1970.
    pub updated: u64,
    pub turns: Vec<Turn>,
}

fn now() -> SystemTime {
    SystemTime::now()
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Session {
    pub fn title(&self) -> &str {
        self.turns.first().and_then(|turn| turn.prompt.lines().next()).unwrap_or_default()
    }

    pub fn reply(&self) -> &str {
        self.turns.last().map_or("", |turn| &turn.reply)
    }

    pub fn age(&self) -> String {
        match seconds(now()).saturating_sub(self.updated) / 60 {
            0 => "just now".into(),
            minutes @ 1..60 => format!("{minutes} min ago"),
            minutes @ 60..1440 => format!("{} h ago", minutes / 60),
            minutes => format!("{} d ago", minutes / 1440),
        }
    }
}

/// Newest first. `current` is the session the next prompt goes to; without one, a prompt starts a new session.
#[derive(Debug, Default)]
pub struct Sessions {
    pub list: Vec<Session>,
    pub current: Option<u64>,
}

impl Sessions {
    /// Records a prompt. Returns the session and the turns before this one.
    pub fn begin(&mut self, prompt: &str) -> (u64, Vec<Turn>) {
        let at = self.current.and_then(|id| self.list.iter().position(|session| session.id == id));
        let mut session = match at {
            Some(at) => self.list.remove(at),
            None => {
                let millis = now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
                let newest = self.list.iter().map(|session| session.id).max().unwrap_or(0);
                let id = u64::try_from(millis).unwrap_or(0).max(newest + 1);
                Session { id, updated: 0, turns: Vec::new() }
            }
        };
        let earlier = session.turns.clone();
        session.turns.push(Turn { prompt: prompt.to_owned(), reply: String::new() });
        if session.turns.len() > TURNS {
            // The first prompt stays, as it names the session.
            session.turns.remove(1);
        }
        session.updated = seconds(now());
        let id = session.id;
        self.current = Some(id);
        self.list.insert(0, session);
        self.list.truncate(KEEP);
        (id, earlier)
    }

    /// Records the answer to the last prompt, which belongs to the newest session.
    pub fn finish(&mut self, reply: &str) {
        if let Some(session) = self.list.first_mut() {
            session.updated = seconds(now());
            if let Some(turn) = session.turns.last_mut() {
                reply.clone_into(&mut turn.reply);
            }
        }
    }
}

/// What a new agent is told about the session it continues.
pub fn recap(turns: &[Turn]) -> String {
    if turns.is_empty() {
        return String::new();
    }
    let turns: Vec<_> = turns
        .iter()
        .map(|turn| {
            let reply = if turn.reply.is_empty() { "(stopped before finishing)" } else { &turn.reply };
            format!("User: {}\nYou: {reply}", turn.prompt)
        })
        .collect();
    format!(
        "<earlier_in_this_session>\n{}\n</earlier_in_this_session>\nThe files may have changed since.\n\n",
        turns.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::{Sessions, recap};

    #[test]
    fn a_session_continues_until_a_new_one_starts() {
        let mut sessions = Sessions::default();
        let (first, earlier) = sessions.begin("make it green");
        assert!(earlier.is_empty() && recap(&earlier).is_empty());
        sessions.finish("Made it green.");
        let (same, earlier) = sessions.begin("darker");
        assert_eq!((same, earlier.len()), (first, 1));
        assert!(recap(&earlier).contains("User: make it green\nYou: Made it green."));

        sessions.current = None;
        let (second, earlier) = sessions.begin("bigger text");
        assert!(second != first && earlier.is_empty());

        sessions.current = Some(first);
        assert_eq!(sessions.begin("undo the darker part").1.len(), 2);
        let titles: Vec<_> = sessions.list.iter().map(|session| session.title()).collect();
        assert_eq!(titles, ["make it green", "bigger text"], "the one used last comes first");
    }

    #[test]
    fn long_sessions_keep_their_name() {
        let mut sessions = Sessions::default();
        for n in 0..60 {
            sessions.begin(&format!("prompt {n}"));
        }
        assert_eq!((sessions.list.len(), sessions.list[0].turns.len()), (1, super::TURNS));
        assert_eq!(sessions.list[0].title(), "prompt 0");
    }
}
