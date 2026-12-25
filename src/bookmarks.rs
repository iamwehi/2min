//! Bookmarks: "bm" lists them, "bm <address> <name>" adds one, "bm delete <name>" deletes one.
use std::cmp::Reverse;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::search::score;

const LISTED: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Open(Bookmark),
    Add(Bookmark),
    /// Adding an address that is already there gives it the new name.
    Rename(Bookmark),
    Delete(Bookmark),
    /// How to add one.
    Hint,
}

/// The address without what every address has.
pub fn short(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.strip_prefix("www.").unwrap_or(rest).trim_end_matches('/')
}

pub fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// The full address, if the word is one: with any scheme, or a host name without.
fn address(word: &str) -> Option<String> {
    if let Some((scheme, rest)) = word.split_once("://") {
        let valid = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
        return (valid && !rest.is_empty()).then(|| word.to_owned());
    }
    let place = word.split(['/', '?', '#']).next()?;
    let (host, port) = place.split_once(':').unwrap_or((place, "80"));
    if port.parse::<u16>().is_err() {
        return None;
    }
    if host == "localhost" || host.parse::<std::net::Ipv4Addr>().is_ok() {
        return Some(format!("http://{word}"));
    }
    let labels = host.split('.').all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-'));
    let ending = host.rsplit_once('.').is_some_and(|(_, end)| end.chars().count() > 1 && !end.starts_with(|c: char| c.is_ascii_digit()));
    (labels && ending).then(|| format!("https://{word}"))
}

/// An address with the name before or after it.
fn parse(text: &str) -> Option<(String, Option<String>)> {
    let words: Vec<_> = text.split_whitespace().collect();
    let (url, name) = match words.as_slice() {
        [first, name @ ..] if address(first).is_some() => (address(first)?, name),
        [name @ .., last] => (address(last)?, name),
        [] => return None,
    };
    Some((url, (!name.is_empty()).then(|| name.join(" "))))
}

/// Matching bookmarks with their scores, comparable to those of apps. All of them if nothing is typed.
pub fn find<'a>(list: &'a [Bookmark], text: &str, usage: &HashMap<String, u32>) -> Vec<(u32, &'a Bookmark)> {
    let used = |mark: &Bookmark| usage.get(&mark.url).copied().unwrap_or(0).min(30) * 5;
    let mut found: Vec<_> = list
        .iter()
        // Newest first among equals.
        .rev()
        .filter_map(|mark| {
            if text.is_empty() {
                return Some((used(mark), mark));
            }
            let address = score(short(&mark.url), text).map(|s| s.saturating_sub(100));
            // Scattered letters would match nearly every long address.
            let best = score(&mark.title, text).max(address).filter(|s| *s >= 300)?;
            Some((best + used(mark), mark))
        })
        .collect();
    found.sort_by_key(|(score, _)| Reverse(*score));
    found
}

/// None if the query is not about bookmarks, or only looks like it.
pub fn command(query: &str, list: &[Bookmark], usage: &HashMap<String, u32>) -> Option<Vec<Row>> {
    let query = query.trim();
    let (word, text) = query.split_once(char::is_whitespace).unwrap_or((query, ""));
    if !["bm", "bookmark", "bookmarks"].contains(&word.to_lowercase().as_str()) {
        return None;
    }
    let text = text.trim();
    let (verb, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let matching = |text: &str| find(list, text, usage).into_iter().take(LISTED).map(|(_, mark)| mark.clone());
    if ["delete", "remove", "rm"].contains(&verb.to_lowercase().as_str()) {
        return Some(matching(rest.trim()).map(Row::Delete).collect());
    }
    let adding = verb.eq_ignore_ascii_case("add");
    let mut rows: Vec<_> = matching(text).map(Row::Open).collect();
    if let Some((url, name)) = parse(if adding { rest } else { text }) {
        let old = list.iter().find(|mark| same(&mark.url, &url));
        let row = match (old, name) {
            (Some(old), None) => Row::Open(old.clone()),
            (Some(old), Some(title)) => Row::Rename(Bookmark { title, url: old.url.clone() }),
            (None, name) => {
                let title = name.unwrap_or_else(|| short(&url).split(['?', '#']).next().unwrap_or(&url).to_owned());
                Row::Add(Bookmark { title, url })
            }
        };
        rows.retain(|other| *other != row);
        // "bm node.js" more likely means the bookmark of that name.
        let named = |row: &Row| matches!(row, Row::Open(mark) if mark.title.eq_ignore_ascii_case(text));
        let at = usize::from(rows.first().is_some_and(named));
        rows.insert(at, row);
        rows.truncate(LISTED);
    }
    if rows.is_empty() && (adding || list.is_empty()) {
        rows.push(Row::Hint);
    }
    (!rows.is_empty()).then_some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(title: &str, url: &str) -> Bookmark {
        Bookmark { title: title.into(), url: url.into() }
    }

    fn list() -> Vec<Bookmark> {
        vec![mark("Hacker News", "https://news.ycombinator.com/"), mark("node.js", "https://nodejs.org")]
    }

    fn rows(query: &str) -> Vec<Row> {
        command(query, &list(), &HashMap::new()).unwrap()
    }

    #[test]
    fn adds_addresses() {
        for (query, title, url) in [
            ("bm github.com", "github.com", "https://github.com"),
            ("bm add github.com Hub", "Hub", "https://github.com"),
            ("Bookmark https://www.a.org/x/?q=1 My  Page", "My Page", "https://www.a.org/x/?q=1"),
            ("bm https://www.a.org/x/?q=1", "a.org/x/", "https://www.a.org/x/?q=1"),
            ("bm My Page a.org/x", "My Page", "https://a.org/x"),
            ("bm localhost:3000 dev", "dev", "http://localhost:3000"),
            ("bm 192.168.1.1 router", "router", "http://192.168.1.1"),
            ("bm slack://open chat", "chat", "slack://open"),
        ] {
            assert_eq!(rows(query), [Row::Add(mark(title, url))], "{query}");
        }
        for word in ["github", "a..b", ".com", "me@a.org", "1.5", "a.b", "-a://", "://x", "a.org:port", "https://"] {
            assert_eq!(address(word), None, "{word}");
        }
    }

    #[test]
    fn a_known_address_is_renamed_or_opened() {
        let [news, node] = <[_; 2]>::try_from(list()).unwrap();
        assert_eq!(rows("bm news.ycombinator.com"), [Row::Open(news.clone())]);
        assert_eq!(rows("bm news.ycombinator.com HN"), [Row::Rename(mark("HN", &news.url))]);
        assert_eq!(rows("bm node.js")[0], Row::Open(node));
        assert_eq!(rows("bm node.js").len(), 2);
    }

    #[test]
    fn lists_and_deletes() {
        let [news, node] = <[_; 2]>::try_from(list()).unwrap();
        assert_eq!(rows("bm"), [Row::Open(node.clone()), Row::Open(news.clone())]);
        let used = HashMap::from([(news.url.clone(), 1)]);
        assert_eq!(command("bookmarks", &list(), &used).unwrap()[0], Row::Open(news.clone()));
        assert_eq!(rows("bm hack"), [Row::Open(news.clone())]);
        assert_eq!(rows("bm delete hack"), [Row::Delete(news)]);
        assert_eq!(rows("bm rm").len(), 2);
        assert_eq!(rows("bm delete zzz"), []);
        assert_eq!(command("bm", &[], &HashMap::new()), Some(vec![Row::Hint]));
        assert_eq!(rows("bm add"), [Row::Hint]);
    }

    #[test]
    fn other_searches_are_left_alone() {
        for query in ["", "b", "bmw", "github.com", "bookmark ideas"] {
            assert_eq!(command(query, &list(), &HashMap::new()), None, "{query}");
        }
        assert_eq!(find(&list(), "hn", &HashMap::new()).len(), 1, "initials");
        assert!(find(&list(), "ncbt", &HashMap::new()).is_empty(), "scattered letters");
    }
}
