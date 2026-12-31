# NestTerm: plan to rebuild it in the style of Warp

24 December 2026. Replaces the 23 December `REDESIGN-PLAN.md`.

## 0. Instructions for the coding model

Paste this to the model along with the repository:

> Work through NestTerm-Warp-plan.md in phase order. Before changing code, read every `.rs`, `.glsl`, shell script and `.toml` file in the workspace and keep `docs/read-ledger.md` with one row per file: path, lines, lines read, findings. A file counts as read only when every line has been read. For each bug, write a failing test first, fix it, then run `cargo test --workspace` and `cargo clippy --workspace --all-targets`. Do one bug or feature per commit. Do not run commands to discover completions. Keys go to the PTY unless a verified shell prompt is active. Do not copy Warp code, name, logo or icons. Stop at the end of each phase and report what passed, what failed and what you did not test.

Reading order:

1. `alacritty/src/input/keyboard.rs`, `input/mod.rs`
2. `alacritty/src/display/mod.rs` (input editor, completion, drawing)
3. `alacritty/src/event.rs`, `window_context.rs`
4. `alacritty_terminal/src/event_loop.rs` (OSC scanner), `tty/`
5. `extra/shell-integration/`
6. `alacritty_terminal/src/term/`, `grid/`, `selection.rs` (needed for blocks)
7. `renderer/`, `config/`, and everything left

## 1. Current state

Checked on Linux with a copy of the code:

- It builds, and the 282 existing tests pass.
- Clippy (Rust 1.97) fails with 3 errors in `alacritty_terminal/src/tty/unix/mod.rs`, lines 140 to 156.
- Fixed since the 23 December plan: completion no longer runs `--help`; Ctrl+C, D and Z reach the program when nothing is selected in the editor; completion follows the shell's directory.
- **Coverage of this audit:** I read the main NestTerm paths (input, completion, drawing, shell events, integration scripts), not all of the roughly 70,000 lines. macOS and Windows were not run. Expect the full read to find more.

## 2. Bugs to fix first

Evidence: **R** = reproduced by running it, **C** = found by reading the code.

| # | Level | Evidence | Problem | Fix | Done when |
|---|---|---|---|---|---|
| 1 | Critical | R | In bash without integration, a password typed at a `read -s` prompt shows in plain text in the card. The card captures keys until it has seen a shell mark, and the typed text can enter history. `sudo` and `ssh` prompts take the same path. | Capture only when a mark was seen **and** the shell is at a prompt (`keyboard.rs`, and `paste` in `event.rs`). Inject bash and zsh integration at launch, as is done for fish. | Password prompts always get raw keys |
| 2 | Critical | R | Completion inserts file names unescaped. A file named `a;echo INJECTED` becomes two commands on Enter. `My File.txt` becomes two arguments. | Quote per shell; parse the current word with quotes and escapes | Odd file names round-trip as one argument |
| 3 | High | C | Any output can fake OSC 133 and 7 (`cat` of a file, a remote server), switching key capture back on | Put a random per-session token in NestTerm's marks and ignore others | Printed fake marks change nothing |
| 4 | High | R | Clicking a palette item types its name into the command line instead of running it | Send click and Enter through one `run_action` function | Every item works by mouse and keyboard |
| 5 | High | R (unit probe) | Typing while the palette is open replaces the actions with shell completions | Give the palette its own query and filtered list | Typing filters actions; the draft is unchanged |
| 6 | High | C | Popup drawing scrolls from `sel - 3`, click handling from `sel - 5`, so a click in a scrolled list picks the wrong row | One shared layout function | Click selects the row under the pointer |
| 7 | High | R | A full-screen program gets 30 rows in a window that fits about 39: the hidden card's space stays reserved | Recompute size when the screen mode changes; hide the card while programs run | `stty size` in `vim` matches the window |
| 8 | High | C | Opening or closing the popup resizes the PTY, so the shell redraws | Draw popups over the grid | No size change on Tab |
| 9 | Medium | C | The palette's "New tab" is compiled for macOS only, so it does nothing on Linux and Windows | Implement tabs, or hide the item until they exist | No dead menu items |
| 10 | Medium | R (unit probe) | Typing `cd dow` suggests `nloads/`, giving `cd downloads/` for a folder named `Downloads` | Replace the whole word with the real name | Accepted paths exist |
| 11 | Medium | C | Multi-line paste is joined with spaces, which changes what a script does. The macOS Cmd+V path keeps newlines, so the two differ. | Real multi-line editing; one paste path; bracketed paste on submit | Pasted text runs as written, only after Enter |
| 12 | Medium | C | Completion scans the disk on the UI thread while drawing, and the whole window repaints every frame | Worker thread, cancel stale requests, restore damage tracking | No disk access in draw; idle CPU near zero |
| 13 | Medium | C | Cursor and selection count characters, not cell widths, so CJK and emoji misalign; Arabic is not shaped | Use display width now; add text shaping and bidirectional layout with the new UI | Mixed Arabic and English edits correctly |
| 14 | Medium | C (likely) | Ctrl+R goes to the shell while its prompt is hidden, so shell and card can hold different lines | Own history search in the editor | One source of truth for the line |
| 15 | Low | R | Chip backgrounds do not line up with their labels; the popup footer collides with the chip row | Lay out in pixels from measured text | Screenshot tests at 1x and 2x |
| 16 | Low | C | History is lost on restart | SQLite, owner-only permissions, opt-out | Survives restart |
| 17 | Low | R | Clippy fails | Apply the `?` suggestion | Clippy is clean |

## 3. Design

```
┌──────────────────────────────────────────────┐
│ ● ● ●   [ Search or run a command  ⌘P ]   ⚙ │
├──────────┬───────────────────────────────────┤
│ Tabs     │ ~/app  main  1.2s                 │
│ ▸ app  ● │ $ cargo build                     │
│   server │   Finished dev profile            │
│   ssh    ├───────────────────────────────────┤
│          │ ~/app  main  exit 1           ⋯   │
│          │ $ cargo test                      │
│  + New   ├───────────────────────────────────┤
│          │ [~/app] [main ±3]                 │
│          │ ❯ git commit -m "|"               │
└──────────┴───────────────────────────────────┘
```

| Token | Value |
|---|---|
| Window background | `#1a1a1a`, 92%, blur |
| Surface / selected / border | `#242424` / `#333333` / `#2e2e2e` |
| Text / muted | `#e8e8e8` / `#9a9a9a` |
| Accent / success / error | `#34d399` / `#4ade80` / `#f87171` |
| Terminal and UI type | Monospace 14 pt; sans 13 px |
| Spacing and corners | 4 px grid; 6 px rows, 10 px panels |

All colours come from the theme file; none are written into drawing code. Blocks replace the large bottom card: a slim input that grows with its text.

**UI layer:** keep Alacritty's renderer for terminal cells and trial `egui` for panels and menus. Before committing, check input methods, Arabic text, HiDPI, latency and idle CPU. egui's Arabic support may not be enough, in which case shape text with `cosmic-text`.

**Blocks:** keep one live `Term` for the running command. When it finishes, move its rows into an immutable block and draw a virtualised list. This is the largest and riskiest piece.

## 4. Feature checklist

| Area | Features | Now | Phase |
|---|---|---|---|
| Blocks | Header, exit status, copy, rerun, search, filter, bookmark, sticky header, share | Metadata only | 3 |
| Editor | Click, select, undo, multi-line, syntax colour, Vim keys | Partial | 2 |
| Suggestions | Completions, history ghost, command corrections, next command | Partial | 2, 4 |
| Search | Command palette, command search, rich history | Basic palette | 4 |
| Workspace | Tabs, vertical tabs, splits, launch configurations, session restore, global hotkey | macOS native tabs | 5 |
| Appearance | Themes, custom themes, custom prompt, input position, transparency, blur | Partial | 1, 5 |
| Shells | bash, zsh, fish, PowerShell, subshells, SSH integration | bash, zsh, fish | 1, 5 |
| Saved content | Workflows, notebooks, environment variables, Markdown viewer | None | 6 |
| AI | Command suggestions, chat, explain error, agent with approval, full-screen program control, MCP, rules, voice | None | 7 |
| Code | Editor, file tree, diff review | None | 8 |
| Teams and cloud | Sync, team drive, session sharing, web access, cloud agents, SSO | None | 9 |
| Safety | Secret redaction, no telemetry, AI off switch | Partial | 1, 7 |

Phase 9 needs a server, accounts and ongoing cost. It is not a terminal change, so decide on it separately.

## 5. Phases

| Phase | Work | Exit test |
|---|---|---|
| 0 | Bugs 1, 2, 4, 5, 6, 7, 9, 10, 17; full read ledger | Tests and clippy pass; password and `vim` checks pass |
| 1 | Shell integration and state machine (bug 3), theme tokens, move NestTerm code out of Alacritty files | Unknown shells fall back to a plain terminal |
| 2 | New editor and completion engine (bugs 11 to 16) | Multi-line, Arabic and input methods work |
| 3 | Blocks | 10,000 blocks scroll smoothly; resize keeps content |
| 4 | Palette, history search, corrections | Full keyboard control |
| 5 | Tabs, splits, settings, SSH | Each pane has its own shell and state |
| 6 to 9 | Saved content, AI, code tools, cloud | Planned in detail when reached |

Release after phase 3. Phases 0 to 3 give the core Warp feel.

New code goes in `nestterm_shell/`, `nestterm_blocks/`, `nestterm_complete/` and `alacritty/src/ui/`.

## 6. Platforms and packaging

- Scripts: `scripts/build-macos.sh`, `build-windows.ps1`, `build-ubuntu.sh`, `build-fedora.sh`, `build-arch.sh`, each run in CI.
- Blur: macOS and KDE Wayland through `winit`; Hyprland through a compositor rule that the docs provide; KDE X11 and Windows need platform code. Test each on real hardware.

## 7. AI safety rules

Off by default. Show what will be sent and redact secrets. Treat terminal output as untrusted. Every command an agent proposes needs approval.

## 8. Licensing

Keep Alacritty's licence notices. Warp's client is now open source: its UI crates `warpui` and `warpui_core` are MIT and the rest is AGPL v3 ([README](https://raw.githubusercontent.com/warpdotdev/warp/master/README.md)). Copying AGPL code brings AGPL duties, so build from observed behaviour. Feature names in section 4 follow [Warp's feature list](https://www.warp.dev/all-features) and docs.
