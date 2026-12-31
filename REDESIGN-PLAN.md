# NestTerm redesign plan: a Warp-style terminal

December 23, 2026 · Based on a read of alacritty-nestterm.zip. The code was not compiled or run.

## Summary

NestTerm is an Alacritty fork (Rust, OpenGL) with a frosted dark theme and a custom command bar. The goal is to make it look and behave like Warp: command blocks, an editor-style input, tabs and splits, a command palette and optional AI.

The key change is to make NestTerm **understand the shell**. Today it cannot tell a prompt from a running program, which causes most of the problems below. Fix that first, then build the design on top.

Match Warp’s layout and interaction patterns, but use your own name, logo and icons.

## Fix these first

| Priority | Problem in the current code | Fix |
| --- | --- | --- |
| Critical | Typing can **execute programs**. The completion engine runs `<command> --help` (or `-h`) while you type. Typing ` python3 wipe.py  ` and more can run that script before you press Enter. | Remove the process launch in `help_candidates`. Use static specs and files only. |
| Critical | Ctrl+C is captured by the bar and only clears the text, so it cannot interrupt a running command. Ctrl+D, Ctrl+Z, Ctrl+L and Ctrl+R are swallowed. | Send all keys to the PTY unless the shell is at a prompt. Until that is detected, turn the bar off by default. |
| Critical | A password typed at a `sudo` or `ssh` prompt goes into the bar, shows as plain text and is saved to the bar’s history. | Same rule: no input bar while a program is running. |
| High | Completion and the folder label use the app’s working directory, not the shell’s. After `cd`, both are wrong. | Get the directory from the shell (OSC 7). |
| Medium | `--help` runs on the UI thread, so a slow command freezes the window. | Do all completion on a worker thread. |
| Medium | The popup shows 6 items, but Tab can cycle past them to hidden ones. | Scroll the list with the selection. |

Completion, state, drawing and key handling are also mixed into `display/mod.rs` and `input/keyboard.rs`, with no tests for the new code. This will make upstream Alacritty merges harder.

## Product design

### Window layout

```
┌──────────────────────────────────────────────┐
│ ● ● ●   [ Search or run a command  ⌘P ]   ⚙ │
├──────────┬───────────────────────────────────┤
│ Tabs     │ ~/app  main  · 1.2s               │
│ ▸ app  ● │ $ cargo build                     │
│   server │   Finished dev profile            │
│   ssh    ├───────────────────────────────────┤
│          │ ~/app  main  · exit 1          ⋯  │
│          │ $ cargo test                      │
│          │   2 tests failed                  │
│  + New   ├───────────────────────────────────┤
│          │ [~/app] [main ±3]                 │
│          │ ❯ git commit -m "|"               │
└──────────┴───────────────────────────────────┘
```

### Visual system

This keeps your current palette and gives each color one job.

| Token | Value | Use |
| --- | --- | --- |
| bg.base | #1a1a1a at 92% with blur | Window background |
| bg.surface | #242424 | Sidebar, input, menus |
| bg.selected | #333333 | Selected row, block or tab |
| border | #2e2e2e, 1 px | Block dividers, panels |
| text.primary | #e8e8e8 | Commands and output |
| text.muted | #9a9a9a | Metadata and hints |
| accent | #34d399 | Focus, caret, active tab |
| success | #4ade80 | Success states |
| error | #f87171 | Failed block stripe and exit code |

- **Type:** JetBrains Mono 14 pt for terminal and input; a bundled sans font at 13 px for interface labels. Check and include each font’s license.
- **Spacing:** a 4 px grid, with 8, 12 and 16 px as the usual gaps.
- **Corners:** 6 px for chips and rows, 10 px for input and menus.
- **Motion:** 120 to 160 ms fades for menus. No animation on terminal output, and a reduced-motion setting.
- **Themes:** dark, light and follow-system, loaded from TOML.

### Components

| Component | Behavior |
| --- | --- |
| Block | One command plus its output. Header shows directory, branch, duration and exit code. Failed blocks get a red stripe and tint. |
| Block actions | Select, copy command, copy output, rerun (inserts, does not execute), find within, bookmark, collapse. |
| Sticky header | The command stays pinned while you scroll long output. |
| Input editor | Click to place the cursor, select by word, multi-line, undo, syntax color, bracket pairing, grey history suggestion. |
| Context chips | Directory, git branch and change count, virtual environment, SSH host. |
| Completion menu | Anchored at the caret. Icon, name, description, match highlighting, keyboard and mouse control. |
| History search | Ctrl+R opens a fuzzy list with directory, time and exit status. |
| Command palette | Cmd+P or Ctrl+Shift+P. Searches actions, tabs, themes, settings and saved workflows. |
| Tabs and splits | Vertical sidebar (collapsible) or top bar. Split right or down, drag to resize, restore on restart. |
| Saved workflows | Parameterized commands stored as local files. |
| Settings | Visual panel that writes the same TOML file, so hand editing still works. |
| Empty state | A short shortcut list in a new window. |

### Keyboard map

| Action | macOS | Linux and Windows |
| --- | --- | --- |
| Command palette | ⌘P | Ctrl+Shift+P |
| New tab | ⌘T | Ctrl+Shift+T |
| Split right / down | ⌘D / ⇧⌘D | Ctrl+Shift+D / Ctrl+Shift+E |
| Focus input | ⌘L | Ctrl+Shift+L |
| Previous / next block | ⌘↑ / ⌘↓ | Ctrl+↑ / Ctrl+↓ |
| Clear blocks | ⌘K | Ctrl+Shift+K |
| Find | ⌘F | Ctrl+Shift+F |
| Ask AI | ⌘I | Ctrl+Shift+I |

Cmd+I currently hides your bar, so move that toggle into the command palette.

## Architecture

### Shell integration

Small scripts for zsh, bash, fish and PowerShell tell the terminal what is happening, using standard escape codes.

| Signal | Meaning |
| --- | --- |
| OSC 133;A | Prompt starts |
| OSC 133;B | Prompt ends, ready for input |
| OSC 133;C | Command starts running |
| OSC 133;D;code | Command finished, with exit code |
| OSC 7 | Current working directory |

- The `vte` parser Alacritty uses does not pass these to the terminal, so patch `vte` or add a small stream scanner in `alacritty_terminal/src/event_loop.rs`. The scanner must handle sequences split across reads and keep their position relative to output.
- Load the scripts automatically without overwriting the user’s shell files.
- Add a per-session random token to NestTerm’s own messages, so printed file content cannot easily fake them.
- If no signals arrive (old shell, remote host, tmux), fall back to a classic raw terminal.

### Input state machine

| State | Who receives keys |
| --- | --- |
| At prompt | NestTerm input editor |
| Command running | The program, through the PTY |
| Full-screen app (vim, htop) | The program; blocks and input are hidden |
| Unknown shell | The PTY, in classic mode |

The default is always the PTY. The editor takes over only after a confirmed prompt. Keys typed while a command runs must reach it or be preserved, never dropped.

### Block model

Alacritty has one continuous grid with no room for headers between rows. Keep a live `Term` for the active command, and when it finishes, move its rows into an immutable block. Then draw a virtualized list, so only visible blocks are laid out.

```rust
struct Block {
    id: u64,
    command: String,
    cwd: PathBuf,
    git: Option<GitInfo>,
    started: SystemTime,
    duration: Option<Duration>,
    exit_code: Option<i32>,
    output: GridSnapshot,
    collapsed: bool,
}
```

This is the hardest part. Selection, search, links, resize reflow and scrollback limits all have to work across blocks. Also handle background jobs that print after their block has closed, and `clear`.

### Rendering

| Option | Good | Bad |
| --- | --- | --- |
| Extend the current GL rectangle and text code | Smallest binary, full control | You must build text editing, scrolling, menus and layout yourself |
| **egui over the existing GL context (recommended)** | Ready widgets; Alacritty still draws terminal text | Two text systems to align; the look needs custom styling |
| Move to Warp’s UI crates | Closest to Warp’s look | Effectively a rewrite |

Start with a short trial of egui. Confirm version compatibility with your `winit` and `glutin`, input method (IME) support, HiDPI sharpness, typing latency and idle CPU. Also stop forcing full-window redraws whenever the bar is active, as the code does now.

### Module layout

```
nestterm_shell/     integration scripts, OSC events
nestterm_blocks/    block store, history database
nestterm_complete/  specs, paths, git, ranking (no UI)
alacritty/src/ui/   theme, input, blocks, palette, tabs
alacritty/src/ai/   providers, redaction, approval
```

Keeping new code outside Alacritty’s files makes upstream updates far easier.

### Completion and history

- Never execute anything to discover completions.
- Sources, ranked: history in this folder, global history, command specs, paths, git branches.
- Parse existing fish completion files as data, which your code already starts to do.
- Cancel stale requests while the user types.
- Store history locally in SQLite with owner-only permissions. Offer opt-out, deletion and a rule that skips lines starting with a space.
- Quote file names that contain spaces or special characters.

## AI features (optional, last)

- `#` or Cmd+I turns plain English into a suggested command in the input. The user presses Enter to run it.
- “Explain this error” on a failed block.
- Off by default. Bring your own API key or use a local model; keep keys in the OS keychain.
- Show exactly what will be sent, and redact tokens and passwords. Redaction will not catch everything.
- Treat terminal output as untrusted: text in a log must never trigger an action.
- A multi-step agent comes later, with approval for each command.

## Roadmap

Size is relative effort: S, M, L, XL.

| Phase | Work | Size | Done when |
| --- | --- | --- | --- |
| 0. Safety | Remove `--help` execution; bar off by default; add a build and test pipeline | S | Typing starts no processes; Ctrl+C stops `sleep 100` |
| 1. Shell integration | Scripts, OSC events, state machine, cwd | L | Password prompts and vim always receive raw input |
| 2. UI foundation | egui trial, theme tokens, fonts, module split | M | Themed frame runs on all target systems within latency limits |
| 3. Input editor | Editing, IME, paste, history, suggestions | L | Multi-line and non-English input work |
| 4. Blocks | Block store, list view, actions, search, selection | XL | 10,000 blocks scroll smoothly; resize keeps content |
| 5. Completion | Specs, ranking, menu, Ctrl+R | M | Menu never stalls typing |
| 6. Workspace | Tabs, splits, palette, session restore | L | Each pane has its own shell and state |
| 7. Settings | Settings panel, themes, workflows | M | Every panel change round-trips to TOML |
| 8. AI | Suggestions and explanations with approval | M | Nothing is sent or run without consent |
| 9. Release | Rename, icons, installers, signing, docs | M | Clean install on macOS, Linux and Windows |

Phases 0 to 4 give you the core Warp feel. Ship that before building the rest.

## Quality checks

- **Unit tests:** OSC parsing with split input, the state machine, completion ranking, quoting.
- **Shell tests:** zsh, bash, fish and PowerShell, with popular prompt themes and existing user hooks.
- **Manual matrix:** vim, tmux, ssh, sudo, htop, Python REPL, very large output, emoji and CJK text.
- **Performance targets (to tune after measuring Phase 0):** key-to-screen under 16 ms, near zero idle CPU, output throughput within 10% of plain Alacritty.
- **Accessibility:** full keyboard control, contrast checks, status shown by more than color. Screen reader support needs separate work.

## Licensing and naming

- Alacritty is Apache-2.0. Keep its license and copyright notices, and mark the files you changed.
- Warp’s client is open source: the `warpui` and `warpui_core` crates are MIT, and the rest is AGPL v3 ([summary](https://itsfoss.com/news/warp-goes-open-source/)).
- Copying AGPL code would bring AGPL obligations to your app. Write your own code from observed behavior unless you accept that. MIT code needs its notice kept.
- Finish the rename: binary, app ID, icons, README (it still shows Alacritty’s logo) and a NestTerm config folder that can import the Alacritty file.

## Main risks

| Risk | Response |
| --- | --- |
| Blocks break on unusual shells or prompts | One-click classic mode, always available |
| Performance drops below Alacritty | Benchmark every phase |
| Fork drifts from upstream | Keep changes isolated and merge regularly |
| Scope grows too large | Release after Phase 4; leave cloud sync and team features out |

## Start here

1. Remove the `--help` execution in `help_candidates`.
2. Set `CommandInput.active` to `false` by default.
3. Prototype OSC 133 with zsh and draw one divider per command.
