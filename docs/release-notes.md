NestTerm is a terminal based on Alacritty, with a command editor, output blocks,
tabs, panes and completion.

## Install

Download the file for your system, then run the command in that folder.

| System | File | Command |
|---|---|---|
| Fedora 45 | `.rpm` | `sudo dnf install ./nestterm-*.rpm` |
| Ubuntu 24.04 or later | `.deb` | `sudo apt install ./nestterm_*.deb` |
| Arch Linux | `.pkg.tar.zst` | `sudo pacman -U nestterm-*.pkg.tar.zst` |

The packages are for 64-bit Intel and AMD computers. `SHA256SUMS` has the checksums.

## In this version

- Panes, saved commands with fields to fill in, and blocks over ssh.
- Arabic and Hebrew read from right to left.
- Settings panel, and screen reader support.
- Prompts of several lines are shown in full.
- With hypr-dock, the window follows the dock's wallpaper colours and glass. Turn this
  off with "Match the dock" on the Appearance page of the settings.

What each setting does is explained in
[docs/settings.md](https://github.com/ahmedali-dev/nestterm/blob/improvements/docs/settings.md).
