//! The emoji and kaomoji picker: ":" and part of a name.
use std::collections::HashMap;

/// Character, names, description and tags, from gemoji (see assets/emoji.LICENSE).
const EMOJI: &str = include_str!("../assets/emoji.tsv");
/// Face and keywords.
const KAOMOJI: &str = include_str!("../assets/kaomoji.tsv");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Both,
    Emoji,
    Kaomoji,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub text: String,
    pub title: String,
    pub subtitle: String,
    pub kaomoji: bool,
}

fn parse(query: &str) -> Option<(Wanted, String)> {
    let query = query.trim().to_lowercase();
    let (wanted, rest) = if let Some(rest) = query.strip_prefix(':') {
        (Wanted::Both, rest)
    } else {
        let (word, rest) = query.split_once(' ').unwrap_or((&query, ""));
        match word {
            "emoji" => (Wanted::Emoji, rest),
            "kaomoji" => (Wanted::Kaomoji, rest),
            _ => return None,
        }
    };
    Some((wanted, rest.trim_matches(':').replace('_', " ")))
}

/// Whether the query can only be meant for the picker.
pub fn only(query: &str) -> bool {
    query.trim_start().starts_with(':')
}

/// How well one typed word fits, with names counting more than tags and description.
fn fit(word: &str, names: &str, about: &[&str]) -> Option<u32> {
    let parts = |text: &'static str| move |c: char| text.contains(c);
    if names.split(' ').any(|name| name == word) {
        return Some(1000);
    }
    if names.split(' ').any(|name| name.starts_with(word)) {
        return Some(800);
    }
    if names.split(parts(" _")).any(|part| part.starts_with(word)) {
        return Some(600);
    }
    let words = || about.iter().flat_map(|text| text.split(parts(" _-:,")));
    if words().any(|part| part.eq_ignore_ascii_case(word)) {
        return Some(500);
    }
    if words().any(|part| part.to_lowercase().starts_with(word)) {
        return Some(400);
    }
    (word.len() > 2 && names.contains(word)).then_some(200)
}

/// Every typed word has to fit; the whole text matching a name beats everything.
fn score(text: &str, names: &str, about: &[&str]) -> Option<u32> {
    let joined = text.split_whitespace().collect::<Vec<_>>().join("_");
    if !joined.is_empty() && names.split(' ').any(|name| name == joined) {
        return Some(2000);
    }
    text.split_whitespace().try_fold(1000, |least, word| Some(fit(word, names, about)?.min(least)))
}

/// None if the query does not ask for the picker. With nothing typed yet, the most used come first.
pub fn search(query: &str, usage: &HashMap<String, u32>, limit: usize) -> Option<Vec<Pick>> {
    let (wanted, text) = parse(query)?;
    let used = |text: &str| usage.get(text).copied().unwrap_or(0).min(30) * 10;
    let mut found = Vec::new();
    if wanted != Wanted::Kaomoji {
        for line in EMOJI.lines() {
            let mut fields = line.split('\t');
            let mut next = || fields.next().unwrap_or_default();
            let (emoji, names, about, tags) = (next(), next(), next(), next());
            if let Some(score) = score(&text, names, &[about, tags]) {
                let mut title = about.to_owned();
                title[..1].make_ascii_uppercase();
                let subtitle = names.split(' ').map(|name| format!(":{name}:")).collect::<Vec<_>>().join("  ");
                found.push((score + used(emoji), Pick { text: emoji.into(), title, subtitle, kaomoji: false }));
            }
        }
    }
    if wanted != Wanted::Emoji {
        for (face, keywords) in KAOMOJI.lines().filter_map(|line| line.split_once('\t')) {
            // As a tag, so an emoji of that name comes first.
            if let Some(score) = score(&text, "", &[keywords]) {
                let pick = Pick { text: face.into(), title: face.into(), subtitle: keywords.into(), kaomoji: true };
                found.push((score + used(face), pick));
            }
        }
    }
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let mut picks: Vec<_> = found.into_iter().map(|(_, pick)| pick).collect();
    if wanted == Wanted::Both {
        // Emoji are many: keep room for a few kaomoji.
        let room = picks.iter().filter(|pick| pick.kaomoji).count().min(limit / 3);
        let mut kept = 0;
        picks.retain(|pick| {
            kept += usize::from(!pick.kaomoji);
            pick.kaomoji || kept <= limit - room
        });
    }
    picks.truncate(limit);
    Some(picks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(query: &str) -> String {
        search(query, &HashMap::new(), 10).unwrap().first().map(|pick| pick.text.clone()).unwrap_or_default()
    }

    #[test]
    fn finds_by_name_tag_and_keyword() {
        for (query, expected) in [
            (":smile", "😄"),
            (":smile:", "😄"),
            (":+1", "👍"),
            (":-1", "👎"),
            (":heart_eyes:", "😍"),
            (":heart eyes", "😍"),
            (":thumbsup", "👍"),
            (":tada", "🎉"),
            (":shrug", "🤷"),
            ("kaomoji shrug", "¯\\_(ツ)_/¯"),
            ("kaomoji table flip", "(╯°□°)╯︵ ┻━┻"),
            ("emoji poland", "🇵🇱"),
        ] {
            assert_eq!(first(query), expected, "{query}");
        }
        assert_eq!(first(":qqqq"), "");
        assert!(search(":shrug", &HashMap::new(), 10).unwrap().iter().any(|pick| pick.kaomoji));
    }

    #[test]
    fn opens_with_a_mix_and_the_most_used_first() {
        let picks = search(":", &HashMap::from([("🦀".to_owned(), 3)]), 10).unwrap();
        assert_eq!((picks.len(), picks[0].text.as_str()), (10, "🦀"));
        assert_eq!(picks.iter().filter(|pick| pick.kaomoji).count(), 3);
    }

    #[test]
    fn other_searches_are_left_alone() {
        for query in ["", "smile", "emojis", "2:30", "http://x"] {
            assert_eq!(search(query, &HashMap::new(), 10), None, "{query}");
        }
    }

    #[test]
    fn the_lists_are_well_formed() {
        assert!(EMOJI.lines().all(|line| line.split('\t').count() == 4 && line.split('\t').take(3).all(|f| !f.is_empty())));
        assert!(EMOJI.lines().all(|line| line.split('\t').nth(2).unwrap().is_char_boundary(1)));
        assert!(KAOMOJI.lines().all(|line| line.split('\t').count() == 2));
    }
}
