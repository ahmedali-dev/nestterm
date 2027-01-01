# Where settings are kept

| What | File | Changed by |
|---|---|---|
| Font, window size, key bindings, colours without a theme, the shell to start | `~/.config/nestterm/nestterm.toml` | you, in an editor |
| Theme, tabs, input and block style, spacing, completion, session restore, hidden secrets | `~/.config/nestterm/settings` | the settings tab |
| Your own themes | `~/.config/nestterm/themes/` | the settings tab, or you |
| Saved commands | `~/.config/nestterm/commands` | the palette, or you |
| Typed commands, and what worked where | `history`, `runs`, `places` and `folders` in the same folder | NestTerm |
| Tabs of the last window | `~/.config/nestterm/sessions/` | NestTerm |
| Answers about blocks over ssh | `~/.config/nestterm/ssh-hosts` | the question at login |

`$XDG_CONFIG_HOME` takes the place of `~/.config` where it is set.

## nestterm.toml and alacritty.toml

`nestterm.toml` has the format of `alacritty.toml`. NestTerm takes the first file
which exists:

1. `~/.config/nestterm/nestterm.toml`
2. `/etc/nestterm/nestterm.toml`
3. `~/.config/alacritty/alacritty.toml` and the other places Alacritty looks

So an existing Alacritty config goes on working. To keep the two apart:

```sh
cp ~/.config/alacritty/alacritty.toml ~/.config/nestterm/nestterm.toml
```

## When both say something

- A theme replaces the colours of `nestterm.toml`. "Default" uses those of the file.
- "Match the dock" (Settings > Appearance, on at first) goes before both where
  hypr-dock is installed. The background and the accent are then the dock's, which
  follow the wallpaper. So does the transparency, though the window stays more solid
  than the dock to keep text readable. Colours of text stay those of the theme.
- The settings tab never writes to `nestterm.toml`.
- "Forget typed commands" in the palette empties the typed commands and the saved
  sessions. It leaves saved commands and settings alone.

## Names which stay

The environment variables (`ALACRITTY_LOG`, `ALACRITTY_SOCKET`, …), `TERM=alacritty`
and the manual pages keep Alacritty's name, because other programs rely on them or
because they describe what both share.
