use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::json;

use crate::agent::Editor;
use crate::lua::Host;
use crate::search::{calculate, score};
use crate::store::{Store, defaults, valid_name};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> (Self, Store) {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("2min-test-{}-{id}", std::process::id()));
        let store = Store::at(path.clone()).unwrap();
        (Self(path), store)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn rejects(source: &str) -> String {
    let mut files = defaults();
    files.insert("init.lua".into(), source.into());
    Host::load(&files).err().expect("should be rejected")
}

fn view(body: &str) -> String {
    format!("return {{ view = function(s, ui) {body} end }}")
}

#[test]
fn builtin_interface_loads() {
    Host::load(&defaults()).unwrap();
}

#[test]
fn an_unedited_old_interface_is_upgraded() {
    let (scratch, store) = Scratch::new();
    let first = include_str!("../assets/previous/init-1.lua");
    let second = include_str!("../assets/previous/init-2.lua");
    let current = defaults().remove("init.lua").unwrap();
    let mine = |text: &str| text.replace("#9d6bff", "#a7c080").replace("width = 680", "width = 700");
    let steps = scratch.0.join("steps.json");
    let reopen = || Store::at(scratch.0.clone()).unwrap().files().unwrap().remove("init.lua").unwrap();

    for old in [first, second] {
        store.put("init.lua", old).unwrap();
        assert_eq!(reopen(), current);
    }
    // Someone's own colors and size survive, and the new parts arrive, also in what undo restores.
    std::fs::remove_file(&steps).unwrap();
    store.put("init.lua", &mine(second)).unwrap();
    store.snapshot().unwrap();
    assert_eq!(reopen(), mine(&current));
    store.undo().unwrap();
    assert_eq!(reopen(), mine(&current));
    // Taken out later on purpose: stays out.
    store.put("init.lua", &mine(second)).unwrap();
    assert_eq!(reopen(), mine(second));
}

#[test]
fn broken_interfaces_are_rejected() {
    assert!(rejects("return {").contains("init.lua"));
    assert!(rejects(&view("return ui.text'hi'")).contains("exactly one ui.input"));
    assert!(rejects(&view("return ui.input{ colour = '#fff' }")).contains("colour"));
    assert!(rejects(&view("return ui.input{ color = 'red' }")).contains("invalid color"));
    assert!(rejects(&view("return ui.input{ width = 0/0 }")).contains("between 0 and 4000"));
    let glass = |body: &str| format!("return {{ glass = function(s) {body} end, view = function(s, ui) return ui.input{{}} end }}");
    assert!(rejects(&glass("return { radius = 900 }")).contains("glass.radius"));
    assert!(rejects(&glass("if s.agent.running then error('busy') end")).contains("busy"));
    // Only fails once there are results, which the samples cover.
    assert!(rejects(&view("if #s.results > 0 then error('late') end return ui.input{}")).contains("late"));
}

#[test]
fn lua_is_contained() {
    assert!(rejects("while true do end").contains("too long"));
    assert!(rejects("while true do pcall(function() while true do end end) end").contains("too long"));
    assert!(rejects("local t = {} while true do t[#t+1] = string.rep('x', 1e6) .. #t end").contains("memory"));
    let probe = "for _, n in {'io','require','loadstring','package'} do assert(getfenv()[n] == nil, n) end \
                 assert(os.execute == nil and os.remove == nil and os.getenv == nil) ";
    let mut files = defaults();
    files.insert("init.lua".into(), format!("{probe}{}", view("return ui.input{}")));
    Host::load(&files).unwrap();
}

#[test]
fn names_cannot_escape() {
    for good in ["init.lua", "plugins/web.lua", "plugins/a-b_1.lua"] {
        assert!(valid_name(good), "{good}");
    }
    for bad in ["../init.lua", "/etc/hosts", "plugins/../init.lua", "plugins/.lua", "approvals.json", "plugins/a/b.lua"] {
        assert!(!valid_name(bad), "{bad}");
    }
}

#[test]
fn agent_edits_are_checked_saved_and_undone() {
    let (_scratch, store) = Scratch::new();
    let editor = Editor::new(store.clone());
    let before = store.files().unwrap();

    let broken = editor.call("write_file", &json!({ "path": "init.lua", "content": "return 1" }));
    assert!(broken.unwrap_err().starts_with("not saved"));
    assert!(editor.call("write_file", &json!({ "path": "approvals.json", "content": "{}" })).is_err());
    assert_eq!(store.files().unwrap(), before);
    assert!(!store.undo().unwrap(), "a rejected edit leaves nothing to undo");

    editor
        .call("edit_file", &json!({ "path": "init.lua", "old_text": "width = 680", "new_text": "width = 500" }))
        .unwrap();
    let plugin = "return { search = function(q) return {} end }";
    editor.call("write_file", &json!({ "path": "plugins/new.lua", "content": plugin })).unwrap();
    assert_eq!(Host::load(&store.files().unwrap()).unwrap().width, 500.0);

    assert!(store.undo().unwrap(), "both edits are one step");
    assert_eq!(store.files().unwrap(), before);
    assert!(!store.undo().unwrap());
}

#[test]
fn approval_ends_when_the_plugin_changes() {
    let (_scratch, store) = Scratch::new();
    assert!(!store.approved("plugins/a.lua", "one"));
    store.approve("plugins/a.lua", "one").unwrap();
    assert!(store.approved("plugins/a.lua", "one"));
    assert!(!store.approved("plugins/a.lua", "two"));
}

#[test]
fn arithmetic() {
    for (input, expected) in [
        ("2+3*4", "14"), ("(2+3)*4", "20"), ("-2^2", "-4"), ("2^3^2", "512"), ("10/4", "2.5"),
        ("0.1+0.2", "0.3"), ("1,000*2", "2000"), ("7%4", "3"), ("2*-3", "-6"),
    ] {
        assert_eq!(calculate(input).as_deref(), Some(expected), "{input}");
    }
    for input in ["42", "safari", "1/0", "2+", "(1+2", "", "1.2.3+1", &"(".repeat(150)] {
        assert_eq!(calculate(input), None, "{input}");
    }
}

#[test]
fn better_matches_rank_higher() {
    let ranked = ["Mail", "Mailbox Tool", "Google Mail", "Voicemail"].map(|name| score(name, "mail").unwrap());
    assert!(ranked.is_sorted_by(|a, b| a > b), "{ranked:?}");
    assert!(score("Visual Studio Code", "vsc").is_some());
    assert!(score("Safari", "xyz").is_none());
}

#[test]
fn every_emoji_has_a_picture() {
    let blank = |text: &str| crate::platform::emoji(text).is_none_or(|pixels| pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0));
    assert!(blank(" "));
    let lines = include_str!("../assets/emoji.tsv").lines();
    let missing: Vec<_> = lines.filter_map(|line| line.split('\t').next()).filter(|emoji| blank(emoji)).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn a_damaged_bookmarks_file_is_not_taken_for_an_empty_one() {
    let (scratch, store) = Scratch::new();
    assert_eq!(store.bookmarks().unwrap(), []);
    let list = [crate::bookmarks::Bookmark { title: "a".into(), url: "https://a.org".into() }];
    store.save_bookmarks(&list).unwrap();
    assert_eq!(store.bookmarks().unwrap(), list);
    std::fs::write(scratch.0.join("bookmarks.json"), "[{").unwrap();
    assert!(store.bookmarks().is_err());
}
