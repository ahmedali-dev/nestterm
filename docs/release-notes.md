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

- A new logo: a bird with a prompt for a beak, in nested panes. Linux also gets
  simpler icons for small sizes.
- The command which stays at the top of long output is now the head of its block: as
  wide, and with its text in line with the output. Long commands are shortened in the
  middle, so that a file name at the end stays in sight.
- Settings > Input > **Bottom margin** keeps up to 200 pixels free under the command
  input.

What each setting does is explained in
[docs/settings.md](https://github.com/ahmedali-dev/nestterm/blob/improvements/docs/settings.md).
