# NestTerm UI plan: input styles and output borders

25 December 2026. Follows `NestTerm-Warp-plan.md`.

## 0. Instructions for the coding model

> Implement NestTerm-UI-plan.md in phase order. Add tests with each change, then run `cargo test --workspace` and `cargo clippy --workspace --all-targets`. Keys go to the PTY unless a verified shell prompt is active. Never run a program to draw the prompt. Colours and symbols come from the theme, not from drawing code. After each phase, send screenshots of every style at 1x and 2x and list what you did not test.

## 1. Where the code stands

Checked on Linux: 283 tests pass, Clippy is clean, and bash integration now loads by itself. Quoting, palette click and filtering, popup scrolling and the Linux "New tab" item are fixed in code.

Fix these before the new UI:

| Problem | Evidence | Fix |
|---|---|---|
| A macOS login shell ignores `--rcfile`, so bash integration cannot load there, and the editor now stays off without it | Reproduced with bash on Linux by starting it as a login shell; not run on macOS | Start bash as non-login with an rc file that sources the login profile first |
| Injected bash code replaces `PROMPT_COMMAND`, dropping hooks from starship, direnv and others | Reproduced the assignment | Append to it |
| Injected bash and zsh code blanks `PS1` / `PROMPT`, hiding the user's oh-my-zsh or starship prompt | Read | Blank it only when a NestTerm style is selected |
| Fake OSC 133 marks in program output are still accepted | Read | Per-session token |
| Opening the popup still resizes the PTY | Read | Draw it over the grid |
| Chip backgrounds do not line up with their text | Seen in screenshot | Section 3 layout |

`docs/read-ledger.md` marks every file `partial`, so the full code read is still open.

## 2. Remove the text under the input

Remove the `Last: … · Tab complete · Cmd+P palette` line, the `Program running · Ctrl+C interrupt …` line, and the popup's `Tab cycle · Enter accept · Esc close` row.

In `display/mod.rs` and `input/mod.rs`:

- Delete the `footer` string and its draw call.
- Replace the fixed numbers `8` (reserved lines), `7` (footer lines) and `popup + 2 .. popup + 4` (mouse hit test) with one `InputLayout { chip_row, input_rows, popup_rect }` used by resize, drawing and clicks.
- Put the running state in the prompt line (spinner and seconds).
- List shortcuts in the command palette instead.

**Done when:** nothing is drawn below the input, the grid gains those rows, and clicking places the cursor correctly in every style.

## 3. Input styles

Six built-in styles. All share one editor; only the frame and the segments differ.

**1. Lean** (like starship's default)
```
~/app on  main [!2] via  v22 took 3s
❯ npm run build▏
```

**2. Powerline** (like oh-my-zsh `agnoster`)
```
  khald  ~/app   main ±  
$ npm run build▏
```
Filled segments joined by arrow shapes.

**3. Arrow** (like oh-my-zsh `robbyrussell`)
```
➜  app git:(main) ✗ npm run build▏
```

**4. Boxed**
```
╭─ ~/app ──  main ──────────────── 14:32 ─╮
│ ❯ npm run build▏                        │
╰─────────────────────────────────────────╯
```

**5. Two-line connected** (like Powerlevel10k)
```
╭─ ~/app   main                    ✔  3s
╰─❯ npm run build▏
```

**6. My shell prompt:** the shell draws its own oh-my-zsh or starship prompt in the grid, and NestTerm adds only the input line under it. This keeps the user's real setup.

Segments: `user`, `host`, `dir`, `git_branch`, `git_status`, `runtime` (node, php, rust, python), `duration`, `exit_code`, `jobs`, `time`, `ssh`.

```toml
[nestterm.prompt]
style = "lean"          # lean | powerline | arrow | boxed | connected | shell
left = ["dir", "git_branch", "git_status", "runtime"]
right = ["duration", "exit_code", "time"]
symbol = "❯"
multiline = true
icons = "auto"          # nerd | unicode | ascii
```

Rules:

- Change style from the palette with a live preview, without restarting.
- Collect git status and runtime versions on a worker thread; read version files (`.nvmrc`, `composer.json`, `Cargo.toml`) rather than running tools.
- On narrow windows drop right segments first, then shorten the directory.
- Without a Nerd Font, fall back to plain Unicode.

## 4. Output borders

Each command and its output form one block.

**Card**
```
╭─ ❯ npm run build ─────────────── ✔ 3.2s  ⋯ ─╮
│ vite v7 building for production…            │
│ ✓ built in 3.05s                            │
╰─────────────────────────────────────────────╯
```

**Rail** (most compact)
```
▌ ❯ php artisan test                  ✘ 1  8s
▌ FAIL  Tests\Feature\ListingTest
▌ Tests: 1 failed, 41 passed
```

**Tab**
```
┌──────────────┐
│ ❯ git status │ ~/app · 0.1s
├──────────────┴──────────────────────────────┐
│ On branch main                              │
└─────────────────────────────────────────────┘
```

**Divider:** one thin line between blocks with the command as a header.

| State | Border | Mark |
|---|---|---|
| Running | Accent, slow pulse | spinner and seconds |
| Success | Neutral | ✔ |
| Failed | Red, faint red fill | ✘ and exit code |
| Interrupted | Amber | ■ |
| Selected | Accent, 2 px | actions shown |

Actions on `⋯`: copy command, copy output, copy both, rerun, collapse, search inside, bookmark.

```toml
[nestterm.blocks]
style = "card"          # card | rail | tab | divider | none
radius = 8
spacing = 8
collapse_after_lines = 500
sticky_header = true
```

### How to build it

1. **Record where each block starts and ends.** Today the OSC scanner sends events apart from the grid parser, so a mark has no row. In `event_loop.rs`, parse up to each mark, record the cursor line, then continue.
2. Store line numbers that survive scrollback trimming, and update them on resize and reflow.
3. Draw borders as rectangles in the padding and in gap rows added at render time. Do not write border characters into the grid, or copied text will contain them.
4. Route selection, search, links and mouse clicks through the same row mapping as the gaps.
5. Draw no blocks on the alternate screen. `clear` removes visible blocks but keeps history.
6. With unknown shells or no marks, show plain output.

## 5. Phases

| Phase | Work | Done when |
|---|---|---|
| 1 | Section 1 fixes, remove hint text, `InputLayout` | bash and zsh integration work on macOS and Linux |
| 2 | Prompt segments, Lean and Shell styles | A real starship and oh-my-zsh setup display correctly |
| 3 | Other four styles, palette preview | Screenshots at three window widths |
| 4 | Block row tracking, Rail and Divider | Borders stay attached after scroll, resize and `clear` |
| 5 | Card and Tab, block actions, collapse, sticky header | Copy gives clean text; 10,000 blocks scroll smoothly |

Phase 4 carries the most risk. Rail comes first because it needs only a left margin.
