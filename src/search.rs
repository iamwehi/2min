//! Built-in results: apps, files and arithmetic.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub name: String,
    pub path: String,
}

pub fn apps() -> Vec<App> {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Library/CoreServices/Applications"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Applications"));
    }
    let mut found = Vec::new();
    for root in roots {
        scan(&root, 0, &mut found);
    }
    push(Path::new("/System/Library/CoreServices/Finder.app"), &mut found);
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found.dedup_by(|a, b| a.path == b.path);
    found
}

fn push(path: &Path, found: &mut Vec<App>) {
    // Safari and others are symlinks here, and their icon would carry an alias arrow.
    let real = path.canonicalize();
    let path = real.as_deref().unwrap_or(path);
    if let (Some(name), Some(path)) = (path.file_stem().and_then(|n| n.to_str()), path.to_str()) {
        found.push(App { name: name.into(), path: path.into() });
    }
}

fn scan(directory: &Path, depth: usize, found: &mut Vec<App>) {
    let Ok(entries) = std::fs::read_dir(directory) else { return };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.extension().is_some_and(|e| e == "app") {
            push(&path, found);
        } else if depth < 2 && path.is_dir() {
            scan(&path, depth + 1, found);
        }
    }
}

/// Higher is better; None is no match.
pub fn score(name: &str, query: &str) -> Option<u32> {
    let (name, query) = (name.to_lowercase(), query.trim().to_lowercase());
    if query.is_empty() {
        return None;
    }
    let brevity = 50u32.saturating_sub(u32::try_from(name.chars().count()).unwrap_or(50));
    if name == query {
        return Some(1000);
    }
    if name.starts_with(&query) {
        return Some(800 + brevity);
    }
    let words = || name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    if words().any(|word| word.starts_with(&query)) {
        return Some(600 + brevity);
    }
    if words().filter_map(|word| word.chars().next()).collect::<String>().starts_with(&query) {
        return Some(500 + brevity);
    }
    if name.contains(&query) {
        return Some(400 + brevity);
    }
    let mut rest = name.chars();
    query.chars().all(|q| rest.any(|n| n == q)).then_some(100 + brevity)
}

pub fn match_apps(apps: &[App], query: &str, usage: &HashMap<String, u32>, limit: usize) -> Vec<(u32, App)> {
    let mut ranked: Vec<_> = apps
        .iter()
        .filter_map(|app| {
            let used = usage.get(&app.path).copied().unwrap_or(0).min(30) * 5;
            score(&app.name, query).map(|s| (s + used, app))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    ranked.into_iter().take(limit).map(|(score, app)| (score, app.clone())).collect()
}

/// Apps are listed separately; the rest is what tools generate rather than what people open.
fn is_clutter(path: &str) -> bool {
    path.ends_with(".app")
        || path.split('/').any(|part| {
            part.starts_with('.') || matches!(part, "Library" | "node_modules" | "target" | "__pycache__")
        })
}

/// Looks names up in the Spotlight index, which keeps working when Spotlight's shortcut is off.
pub async fn files(query: String, limit: usize) -> Vec<String> {
    let run = async {
        tokio::time::sleep(Duration::from_millis(120)).await;
        let home = std::env::var_os("HOME")?;
        let mut child = tokio::process::Command::new("/usr/bin/mdfind")
            .arg("-onlyin")
            .arg(home)
            .arg("-name")
            .arg(query)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .ok()?;
        let mut lines = BufReader::new(child.stdout.take()?).lines();
        let mut found = Vec::new();
        while found.len() < limit {
            match lines.next_line().await {
                Ok(Some(line)) if is_clutter(&line) => {}
                Ok(Some(line)) if line.starts_with('/') => found.push(line),
                Ok(Some(_)) => {}
                _ => break,
            }
        }
        Some(found)
    };
    tokio::time::timeout(Duration::from_secs(4), run).await.ok().flatten().unwrap_or_default()
}

/// Evaluates arithmetic. A bare number is not a calculation.
pub fn calculate(input: &str) -> Option<String> {
    let text: String = input.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
    if text.len() > 200 || !text.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    if text.parse::<f64>().is_ok() {
        return None;
    }
    let mut parser = Parser { text: text.as_bytes(), at: 0, depth: 0 };
    let value = parser.sum()?;
    if parser.at != text.len() || !value.is_finite() {
        return None;
    }
    let rounded = format!("{value:.10}");
    let trimmed = rounded.trim_end_matches('0').trim_end_matches('.');
    Some(if trimmed == "-0" { "0".into() } else { trimmed.into() })
}

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn eat(&mut self, any: &[u8]) -> Option<u8> {
        let b = *self.text.get(self.at)?;
        any.contains(&b).then(|| {
            self.at += 1;
            b
        })
    }

    fn sum(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 100 {
            return None;
        }
        let mut left = self.product()?;
        while let Some(op) = self.eat(b"+-") {
            let right = self.product()?;
            left = if op == b'+' { left + right } else { left - right };
        }
        self.depth -= 1;
        Some(left)
    }

    fn product(&mut self) -> Option<f64> {
        let mut left = self.unary()?;
        while let Some(op) = self.eat(b"*/%") {
            let right = self.unary()?;
            left = match op {
                b'*' => left * right,
                b'/' => left / right,
                _ => left % right,
            };
        }
        Some(left)
    }

    fn unary(&mut self) -> Option<f64> {
        let mut negative = false;
        while let Some(sign) = self.eat(b"+-") {
            negative ^= sign == b'-';
        }
        let value = self.power()?;
        Some(if negative { -value } else { value })
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.atom()?;
        if self.eat(b"^").is_none() {
            return Some(base);
        }
        self.depth += 1;
        if self.depth > 100 {
            return None;
        }
        let exponent = self.unary()?;
        self.depth -= 1;
        Some(base.powf(exponent))
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat(b"(").is_some() {
            let value = self.sum()?;
            self.eat(b")")?;
            return Some(value);
        }
        let start = self.at;
        while self.text.get(self.at).is_some_and(|b| b.is_ascii_digit() || *b == b'.') {
            self.at += 1;
        }
        std::str::from_utf8(&self.text[start..self.at]).ok()?.parse().ok()
    }
}
