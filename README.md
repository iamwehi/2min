# 2min

A macOS launcher whose interface you can rewrite while it runs. Type `@` and what you want.

```sh
cargo run              # debug build
scripts/bundle.sh      # target/2min.app, without a Dock icon
```

`⌘Space` opens it once Spotlight's own shortcut is off (System Settings → Keyboard → Keyboard Shortcuts → Spotlight). Until then `⌥Space` does.

| Type | To |
| --- | --- |
| `saf` | find apps and files |
| `12*(3+4)` | calculate, `↵` copies |
| `20 august 2027 + 768 days`, `20.08.27 + 8228 hours`, `20 august - today` | calculate with dates; numeric dates are day first |
| `:smile`, `emoji poland`, `kaomoji shrug` | find an emoji or kaomoji, `↵` copies; `:` alone lists the most used |
| `bm github.com code` | bookmark an address; the name is optional, and a new name for a known address renames it |
| `code`, `bm`, `bm code` | open a bookmark: from any search, from the list of all, or searching only bookmarks |
| `bm delete code` | delete a bookmark, `⌘Z` brings it back |
| `8228 hours in weeks days hours`, `days until 20 august` | convert lengths of time |
| `@make it compact` | change the interface |
| `@`, then ↓ and ↵ | open an earlier session full size (↑↓ scroll, esc goes back), or start a new one |
| `@undo`, `@stop` | undo the last change, stop the agent or a sign-in |
| `@login`, `@quit` | choose the account, quit |

`@` switches to agent mode and disappears, so you type only the request. Backspace in the empty field goes back to search. Sessions are kept in `~/.config/2min/sessions.json`: the prompts and replies, which the agent gets again when you continue one.

Bookmarks are in `~/.config/2min/bookmarks.json`, a list of `{ "title", "url" }` you can also edit by hand.

The agent is [nanocode](https://nanocode.xyz). The first `@` asks you to sign in with Claude, Antigravity or ChatGPT; `login` in agent mode switches later. nanocode keeps the logins in `~/.nanocode`. `ANTHROPIC_API_KEY`, `GEMINI_API_KEY` or `OPENAI_API_KEY` also work, if 2min is started from a shell that sets them.

Google's terms prohibit using an Antigravity login in other apps, and Google can suspend accounts for it. 2min warns before that sign-in. Check each provider's terms before shipping plan logins to other people.

## How it fits together

- `~/.config/2min/init.lua` is the whole interface and `plugins/*.lua` add results. Edits apply while the panel is open. `assets/AGENT.md` documents the Lua API.
- Rust (`src/`) owns the window, search, hotkey and rendering. `node.rs` turns the Lua tree into iced widgets.
- The agent has five tools, all limited to those Lua files: no shell, web or other files. Each write must load and render sample states before it is saved.
- Lua runs in a Luau sandbox with time and memory limits. A plugin needs your approval to run a shell command or open anything but a web page, and again whenever its code changes.
- Debug builds can be driven by script: see `src/drive.rs`.
