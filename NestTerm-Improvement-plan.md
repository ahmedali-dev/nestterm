# NestTerm improvement plan

1 January 2027. Replaces the open parts of `REDESIGN-PLAN.md`, `NestTerm-Warp-plan.md` and `NestTerm-UI-plan.md`.

## 1. Summary

NestTerm's core is sound, so this plan improves it and does not rewrite it. The order is:

1. Fix the bugs that show in daily use (phase 1).
2. Split the largest file and add Linux checks, so later work is safe (phase 2).
3. Polish blocks, search and settings (phase 3).
4. Add the two big missing features: session restore, then split panes (phases 4 and 5).
5. Add extras such as Arabic text shaping, SSH blocks and saved commands (phase 6).

**Start with phase 1.** Its fixes are small, and you will see most of them every day.

### Status on 1 January 2027

All six phases are built, on the git branch `improvements`. What is left:

- **Phase 2:** some drawing functions are still longer than 200 lines, and the key functions have no tests of their own.
- **Phase 3:** the two optional trials, the shell's own prompt above each block and a proportional interface font, were not done.
- **Phase 6:** blocks over SSH need bash at the other end and do not work from fish. Screen reader support is for Linux only. The manual pages still carry Alacritty's name.
- **Speed:** printing takes about 10 to 13% longer than in stock Alacritty, just over the limit of 10%. It was the same after phase 1, so the later phases did not slow it down.

## 2. How this was checked

- **Warp:** the window open on this machine: main view, vertical tabs, block selection, find bar, grey suggestion, restored session and the Appearance settings page. Its command palette and completion menu did not open, so nothing here is based on them.
- **NestTerm:** the current release build on hidden displays with a copy of the real settings and Starship prompt, plus a read of the code each item names.
- **Not checked:** macOS, Windows, fish, high-DPI screens, real GPU speed, and Arabic text on screen.

Evidence labels: **S** = seen on screen, **C** = found by reading the code, **M** = measured.

### Speed against stock Alacritty 0.17 (M)

Two runs each, software rendering, simple prompt.

| | NestTerm | Alacritty |
|---|---|---|
| Start until the shell is ready | 151–155 ms | 147–153 ms |
| Print a 60 MB file | 1.04–1.05 s | 0.96–0.99 s |
| CPU when idle, over 8 s | none measured | none measured |
| Memory | 153 MB | 149 MB |

Keep it this way: printing should stay within 10% of Alacritty, and idle CPU at zero.

## 3. What Warp does better, and what to skip

| Area | Warp | NestTerm now | Plan |
|---|---|---|---|
| After a restart | Old blocks return under "Previous session from …" | Starts empty | Phase 4 |
| Find | Small bar at the top right with match count, regex, match case, find in block, and next/previous | Takes the input's place and shows only "1 line up". It already supports regex and matches case when you type a capital, but nothing says so | Phase 3 |
| Selecting blocks | Ctrl+Up selects the block above; the whole block is highlighted | Blocks are selected by mouse only; Ctrl+Up steps through typed commands | Phase 3 |
| Block tools | Filter button and a "⋮" menu on the block | Copy, use again, bookmark, fold | Phase 3: filter and menu |
| Tabs | Tab search field, title and folder on two lines | Similar, with status colours and Alt+number; no search or renaming | Phase 3 |
| Settings | Sections with headings, sliders, "Open settings file" | Five searchable pages; no button for the file | Phase 3 |
| Interface font | Proportional font for menus, monospace for the terminal | Monospace everywhere | Phase 3, as a trial |

**NestTerm is already ahead here; keep it:** exit code and time on every block, red failed blocks, a pinned command header, and no account or cloud.

**Skip:** cloud drive, teams, referrals and agents. They need servers and accounts, and AI is switched off in this Warp setup anyway.

Copy behaviour only. Do not take Warp's code, icons or name: much of its code is AGPL.

## 4. Phase 1: fix the bugs

Size: S = small, M = medium, L = large.

| # | Problem | Evidence | Fix | Done when | Size |
|---|---|---|---|---|---|
| 1 | After a resize, the prompt keeps its old width, so in a narrower window its right side (clock and frame) is cut off | S | Ask the shell to redraw its prompt after a resize, and send it again; until then, shorten the gap in the middle | The frame is complete at 700 and 1100 px without pressing Enter | M |
| 2 | With tabs hidden, the corner button covers the top right of full-screen programs such as `vi` | S | Hide it while a full-screen program runs; show it when the pointer reaches the corner | Nothing is drawn over `vi`, `htop` or `less` | S |
| 3 | The project folder is read from disk on every drawn frame (`runtime_segment`), even when the result is not shown. A slow network folder could make typing stutter | C | Work it out only for input styles that show it, once per folder | No file reads while drawing | S |
| 4 | Suggestions check whether files exist while you type (`files_exist`, recent folders) | C | Move the checks to the worker that already serves the menu | Typing stays smooth in a slow network folder | M |
| 5 | The other input styles (lean, powerline and so on) still put a three-line prompt on one line | C | Use the new row layout in every style | Three-line Starship shows fully in every style | M |
| 6 | With a very long command, the new scrollbar touches the last button | S | Leave room for the bar | No overlap | S |
| 7 | The branch in the block header is refreshed only when a command ends, so a switch made in another program shows late | C | Check again when the window gets focus | Correct after switching elsewhere | S |
| 8 | Two copies of `extra/`; the bash script in `alacritty/extra` is outdated and lacks the security token | C | Keep one copy | One script, used by all packages | S |
| 9 | The installed `nestterm` package dates from 30 December and lacks all later fixes | S | Rebuild and install the RPM after this phase | `/usr/bin/nestterm` matches the source | S |

## 5. Phase 2: make the core safe to change

| # | Problem | Work | Done when | Size |
|---|---|---|---|---|
| 1 | `display/mod.rs` has 8,108 lines and its `draw` function has 722 | Move code out without changing behaviour: `editor.rs` (typing), `completion.rs`, `input_card.rs`, `block_view.rs`, `settings_view.rs` | No file over 2,000 lines, no function over 200 | L |
| 2 | `key_input` is one 605-line function | One function each for input, menu, palette and settings | Each has its own tests | M |
| 3 | The GitHub checks run on Windows and macOS for each push, and on Linux only for a release; the one Linux file (`.builds/linux.yml`) downloads and checks the original Alacritty, not NestTerm | Add a Linux job: tests, linter and RPM build | A broken Linux build fails the check | S |
| 4 | The prompt is parsed several times per frame | Parse once when it arrives and keep the result with its width | One parse per prompt or resize | S |
| 5 | No automatic check of how things look | Turn the hidden-display scripts used in this work into `scripts/screenshots.sh`: normal, failed, menu, narrow window, `vi`, each tab layout | One command takes all pictures in about a minute | M |
| 6 | Settings live in two places: `alacritty.toml` and `~/.config/nestterm/settings` | Document who owns what; add "Open settings file" for both | No setting exists in both | S |

Do item 5 before item 1: the pictures then prove that moving code changed nothing.

## 6. Phase 3: design improvements

### Blocks
- **Select with the keyboard:** choose keys that do not take Ctrl+Up from command history, such as Ctrl+Shift+Up and Down. On a selected block: copy, copy output only, use again, fold.
- **"⋮" menu** on each block, also on right-click, with every action and its shortcut.
- **Filter:** show only the lines of a block that match some text.
- **Jump to the last failed command** from the palette.
- **Optional:** show your own prompt above each block, as Warp does.

### Find
- A small bar at the top right, so the input stays visible.
- "3 of 17" match count, and find in this block only.
- Visible buttons for regex and match case, which today work without being shown.

### History search (Ctrl+R)
- Show folder, result and age beside each command; the data for successful commands is already saved.
- Shrink the window when the list is short. Four entries now leave it half empty.

### Tabs
- Rename a tab, search tabs, and drag to reorder.
- A desktop notification when a long command ends in a tab you are not looking at, off by default.

### Settings and look
- Headings inside long pages and sliders for sizes in pixels.
- Trial a proportional font for menus and settings only. Keep it only if it looks better in screenshots.
- Check text contrast in every built-in theme and list those below 4.5 to 1.

## 7. Phase 4: session restore (L)

- On exit, save each tab's folder, title and last blocks. On start, show them dimmed under "Previous session from …", with a new shell below.
- Never run an old command again by itself.
- Output can contain passwords. Make files readable only by the owner, limit their size, and offer "Restore tabs only", "Tabs and output" and "Off". Start with **tabs only** as the default.
- "Forget typed commands" also clears saved output.

**Done when:** closing three tabs and reopening brings back all three folders, and a damaged save file never stops NestTerm from starting.

## 8. Phase 5: split panes (L, highest risk)

- Tabs already keep separate state that is swapped in when shown. Panes need several of them drawn at once, so the display must stop assuming one terminal per window. Phase 2 has to come first.
- Split right and down, move with the keyboard, drag the border, zoom one pane, and close.
- One input, belonging to the pane in focus; other panes dim slightly.

**Done when:** `vi` in one pane and a running build in another both get the right size and keys, and printing stays within the 10% limit.

## 9. Phase 6: extras, each on its own

| Feature | Notes | Size |
|---|---|---|
| Arabic text | The code has no text shaping or right-to-left layout, so Arabic letters are placed one per cell, left to right. Start with the input line and menus, then output. Programs like `vi` must keep plain cells | L |
| Blocks over SSH | Load the shell integration on the remote side, only after asking, and never change remote files | L |
| Saved commands | Local files with fill-in fields, found through the palette | M |
| Hide secrets | Cover likely tokens and passwords on screen and in saved sessions; it cannot catch all of them | M |
| Screen reader support | Start with the input, menus and settings | L |
| Finish the rename | The program built is still called `alacritty`; keep reading the old config | M |

## 10. Rules for every change

1. Write a failing test first, or take a "before" picture for visual bugs.
2. Run all tests and the linter (402 tests pass today).
3. Take the screenshots again and compare.
4. After phases 2, 4 and 5, repeat the speed check in section 2.
5. Keys go to the program unless the shell is known to be waiting.
6. No disk or network access while drawing.

The project is not in git yet. **Run `git init` and commit before phase 1**, so every step can be undone.

## 11. Order and decisions

| Phase | Result | Depends on |
|---|---|---|
| 1. Bugs | Daily use feels right | – |
| 2. Core | Safe to change | 1 |
| 3. Design | Closer to Warp's comfort | 1; easier after 2 |
| 4. Session restore | Work survives a restart | 2 |
| 5. Split panes | Several shells in view | 2 |
| 6. Extras | As needed | 2 for Arabic text |

Decisions for you, with a suggested answer:

- **Session restore or split panes first?** Restore: it is less risky and helps every day.
- **How important is Arabic text?** If you use it daily, move it to just after phase 2.
- **Save output between sessions?** Tabs only at first.
