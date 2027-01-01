<p align="center"><img src="extra/logo/nestterm/nestterm-wordmark.svg" width="420" alt="NestTerm"></p>

# NestTerm (modified Alacritty)

Original Warp-inspired UX built on Alacritty (Apache-2.0). It is not
Warp and does not use Warp code or assets.

## Build scripts

```sh
./scripts/build-fedora.sh --install   # Fedora: installs packages, builds, adds to the app menu
./scripts/build-macos.sh --install    # macOS: builds NestTerm.app and copies it to Applications
```

Add `--help` to either for the other options.

## Run

```sh
cargo build --release
./target/release/nestterm
```

Optional portable config:

```sh
cp extra/nestterm.toml ~/.config/nestterm/nestterm.toml
```

Without that file, NestTerm reads your `alacritty.toml`. Which setting is kept
where is explained in [docs/settings.md](docs/settings.md).

## Shell integration (recommended)

The app sets `TERM_PROGRAM=NestTerm`. Scripts only activate inside
NestTerm, hide the shell prompt there, and emit OSC 133/7 so the editor
knows when a program is running and what the shell directory is.

Fish: built in. The app injects integration at spawn (`fish -C ...`),
hides the fish prompt, and shows the shell theme (user, folder, branch,
status) inside the command input. No files to copy.

zsh and bash: built in as well.

## Panes, saved commands, ssh and more

- **Panes**: Ctrl+Shift+D splits to the right and Ctrl+Shift+S down. Ctrl+Alt with
  an arrow goes to another pane, as does a click. Drag the line between two to
  resize them. Ctrl+Shift+Enter gives one the whole tab, or back. Ctrl+Shift+W
  closes the pane first, then the tab. After a restart, panes return as tabs.
- **Saved commands**: "Save this command" in the palette keeps the command in the
  input, or the last one, under a name. `{{host}}` in it is a field to fill in, and
  `{{port=22}}` one with a value. Tab goes to the next field. They are kept in
  `~/.config/nestterm/commands`.
- **ssh**: on the first login to a computer, NestTerm asks whether to show blocks
  there too. It sends its bash script along with the login and writes no file there.
  This needs bash as the login shell at the other end, and bash or zsh at this one.
  Your answers are in `~/.config/nestterm/ssh-hosts`; delete a line to be asked again.
- **Arabic and Hebrew** read from right to left, with joined letters, in the input,
  the menus and the output. Full-screen programs such as `vi` are left alone. The
  font needs the Arabic presentation forms, as Noto Sans Arabic has.
- **Hide secrets** (Settings > Layout, off at first) covers likely passwords and
  tokens in the output. It knows common forms only, so check before you share your
  screen. The input shows what you type, and copying takes the real text.
- **Match the dock** (Settings > Appearance): where hypr-dock is installed, the window
  is glass in its colours and changes along with the wallpaper.
- **Screen readers** (Linux) get the input, the menus, the settings, and how each
  command ended.

## UX

- **Input**: a card with small buttons for the git branch and the last
  result. What your own prompt (Starship, …) shows already is left out.
  Its edge is bright while the window has the keyboard and red
  after a failed command. Mouse selection, undo by word, several lines.
- **Long commands**: the input grows to half of the window at most (12 lines),
  then scrolls. Use the wheel or two fingers over it, with Shift for long lines;
  the caret stays where it is, and typing brings it back into view. Selecting
  past an edge scrolls too. Over a menu, the wheel moves through its entries.
- **Menu**: opens while typing, and right after `cd `. Up and Down choose, **Tab
  accepts**, Right takes the grey text. Sections, file icons, and the contents
  of the chosen folder beside it.
- **Palette** (Ctrl+Shift+P, Cmd+P): searches actions, themes and settings and
  forgives missing letters. Ctrl+R searches earlier commands the same way.
- **Output blocks**: folder and branch at the left, time and status at the
  right. Point at one to copy it, use its command again, bookmark it or hide its
  output. The command stays at the top while long output scrolls; click it to go
  to the start. Copying a block with hidden output copies all of it, but
  searching the output does not look inside hidden parts. Changing the width of
  the window shows hidden output again.
- **Tabs**: show the running command, a spinner while busy and a dot when
  something finished unseen. Drag them to reorder.
- While a program runs, keys go straight to it. A command typed ahead runs next.
  Text typed ahead without Enter is shown above the input, and dropped when you
  send another command.
- Ctrl+C interrupts, and the block says "stopped". If your config binds Ctrl+C to
  `Copy`, it copies while text is selected and interrupts otherwise.
- **Search output** (Ctrl+Shift+F) says when nothing matches, and how far up the
  match is.

## Completion and suggestions

- **Ctrl+A** selects the whole input; Ctrl+C copies it and Ctrl+X cuts it.
  Home goes to the start of the line.
- The grey suggestion comes from your history, including zsh, bash and fish.
  Right arrow takes all of it, Ctrl+Right one word.
- **Ctrl+H and Ctrl+J** go up and down in the menu, the palette and the history
  search, as do the arrow keys and Ctrl+P / Ctrl+N. Without a menu, Ctrl+H
  deletes a letter, Ctrl+J opens the menu, and Ctrl+P / Ctrl+N step through the
  history.
- Any word of a file name finds it: `cat final` lists `Report 2026 - final.pdf`.
  Names too long for the menu are cut in the middle, so that their ends show.
- What you use most comes first. Names given to the same command before, such as
  hosts, are listed under "Used before".
- Suggestions prefer commands which worked in this folder, then the newest ones.
  Names which are no command are never suggested, and turn red in the input.
- After a slip (`gti status`, `git chekcout`, `cd Docuemnts`) the empty input
  offers the corrected command. It also offers what usually comes next, once it
  has followed the last command twice. Right takes it; nothing runs by itself.
- Which command worked where is kept in the file `places` beside `history`.
  "Forget typed commands" in the palette empties both, and a command typed after a space is in neither.
- Up finds earlier commands which start with what you typed.
- Ctrl+Z undoes and Ctrl+Y redoes. Ctrl+Backspace deletes part of a word, such
  as one folder of a path. Ctrl+C drops the draft. Ctrl+D deletes the next
  letter, and only closes the shell when the input is empty.
- Slow lookups, such as manual pages, never hold up typing.
- Folders can be shortened (`cd s/d` then Tab). `cd name` also offers folders
  visited before.
- Installed names are offered for dnf, rpm, apt, pacman, brew, flatpak, pip,
  npm, composer, cargo, systemctl, pkill and kill.
- Options come from fish and zsh completion files (plugins included) and man
  pages. fish abbreviations expand on Space.
- Settings > Completion: the menu while typing, grey suggestions, shell
  history, hidden files, the size of the menu, and
  **Ask with --help** (off by default). When on, NestTerm runs a compiled
  program from your PATH with `--help`, for at most one second, to list its
  options. Scripts are never run.

## Motion, history and closing

- Transitions (tab bar, tab highlight, menus, settings, caret, typing) are
  set under Settings > Layout > Animations: off, fast, normal (default) or slow.
  At normal speed none takes longer than 0.2 s. Nothing redraws once a
  transition ends; a running command redraws ten times a second for its spinner.
- Typed commands are kept in `~/.config/nestterm/history` (owner-readable
  only, last 1000). Start a command with a space to leave it out. Ctrl+R
  searches it; "Forget typed commands" in the palette empties it.
- Closing a tab or window with a running command asks first. This needs
  shell integration.

## Tests

```sh
cargo test -p alacritty
cargo test -p alacritty_terminal
```

### RPM package (Fedora)

    ./scripts/build-rpm.sh              # writes dist/nestterm-*.rpm
    sudo dnf install ./dist/nestterm-*.rpm
    sudo dnf remove nestterm

If you used `build-fedora.sh --install` before, run it with `--uninstall` first:
the menu entry in `~/.local` takes priority over the one from the package.

## Themes

Pick a theme in Settings > Appearance; scroll over the theme cards to see them all.
**Match the system** switches between a light and a dark theme with the system's
mode: macOS, Windows, and Linux desktops which keep GNOME's `color-scheme`
setting. The theme you pick in each mode is kept for it.
Warp's theme files in `alacritty/themes/warp` are Apache-2.0 (see the NOTICE there).

To add your own, put Warp-format `.yaml` files in `~/.config/nestterm/themes/`
and restart NestTerm. More are at https://github.com/warpdotdev/themes.
Background images and gradients in those files are not used.

## Running commands

As in Warp, a command that runs takes the input's place and shows its output
there. Keys go straight to the program. When it finishes, the block moves up and
the input returns. Commands that finish within about 0.1s do not move anything.

## Your own theme and sizes

Settings (Ctrl+Shift+,):

- Type anywhere to search all settings. The round arrow, or Delete, takes a
  setting back to its first value.
- **Appearance**: themes, your own colours and the background. "New copy" copies
  the current theme. Click a colour, type its hex code and press Enter. Changing
  a colour of a built-in theme copies it first. You can rename it, delete it
  (press Delete twice) or import a Warp `.yaml` file. Themes are saved in
  `~/.config/nestterm/themes`.
- **Layout**: Density sets all spacing at once (compact, normal, roomy). Below it
  each margin, padding and corner has its own number, with a live sample.

Click a number and type it, or use the arrows. Block margin is in pixels, from 0
to 144; as the terminal is a grid of lines, the blocks' own padding evens out the
rest. Input padding is in whole lines. **Bottom margin** (Settings > Input) is the
space under the command input, from 0 to 200 pixels.

## Command input

Brackets and quotes close as you type. Typing the closing one steps over it, and
Backspace on an empty pair removes both.

## Prompt

By default the input shows your shell's own prompt (Oh My Zsh, Starship or a
plain `PS1`), with its colours. Change it under Settings > Input > Prompt and
open a new tab. The right-hand prompt is not shown. Bash older than 4.4 (the one
shipped with macOS) prints its prompt with the output instead.

Output stacks upwards from the input.
