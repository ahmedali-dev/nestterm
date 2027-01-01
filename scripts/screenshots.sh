#!/usr/bin/env bash
# Take pictures of NestTerm on hidden displays, to compare before and after a
# change. Nothing appears on your screen and your own settings are not touched.
#
#   scripts/screenshots.sh [-b BINARY] [-o FOLDER] [SCENE...]
#
# Each scene is a file in scripts/screenshots/scenes: `set` lines are written to
# the settings, `zshrc` lines to .zshrc, and the rest is typed (see drive.py).
# Needs mutter, Xwayland, ImageMagick, git and zsh.
set -u
here=$(cd "$(dirname "$0")" && pwd)
bin=$here/../target/release/alacritty out=$PWD/screenshots
while getopts b:o: opt; do
    case $opt in b) bin=$OPTARG ;; o) out=$OPTARG ;; *) exit 2 ;; esac
done
shift $((OPTIND - 1))
bin=$(realpath "$bin") || exit 1
mkdir -p "$out" && out=$(realpath "$out")
for tool in mutter Xwayland import magick git zsh python3; do
    command -v $tool >/dev/null || { echo "missing: $tool" >&2; exit 1; }
done
scenes=("$@")
[ ${#scenes[@]} -gt 0 ] || scenes=($(cd "$here/screenshots/scenes" && ls))
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT

take() {
    local n=$1 scene=$2 w=$work/$2 pids=()
    local file=$here/screenshots/scenes/$scene
    export HOME=$w/home XDG_RUNTIME_DIR=$w/rt SHELL=/usr/bin/zsh LIBGL_ALWAYS_SOFTWARE=1
    export XDG_CONFIG_HOME=$HOME/.config XDG_CACHE_HOME=$HOME/.cache
    export XDG_DATA_HOME=$HOME/.local/share XDG_STATE_HOME=$HOME/.state
    unset WAYLAND_DISPLAY DISPLAY ALACRITTY_SOCKET STARSHIP_SHELL STARSHIP_CONFIG
    mkdir -p "$XDG_CONFIG_HOME"/{alacritty,nestterm} "$HOME"/work/{src,docs} "$XDG_RUNTIME_DIR"
    chmod 700 "$XDG_RUNTIME_DIR"
    printf '%s\n' follow_system=off theme=gruvbox-dark animations=off >"$XDG_CONFIG_HOME/nestterm/settings"
    sed -n 's/^set //p' "$file" >>"$XDG_CONFIG_HOME/nestterm/settings"
    { echo "PROMPT='%~ > '"; sed -n 's/^zshrc //p' "$file"; } >"$HOME/.zshrc"
    sed '/^\(set\|zshrc\) /d' "$file" >"$w/steps"
    cd "$HOME/work" && git init -q -b main . && touch notes.txt "a long name.txt"

    dbus-run-session -- mutter --headless --wayland --no-x11 --wayland-display="wl-$n" \
        --virtual-monitor 1100x700 >"$w/mutter.log" 2>&1 & pids+=($!)
    for _ in $(seq 80); do [ -S "$XDG_RUNTIME_DIR/wl-$n" ] && break; sleep .1; done
    WAYLAND_DISPLAY=wl-$n Xwayland ":$n" -geometry 1100x700 -ac >"$w/x.log" 2>&1 & pids+=($!)
    for _ in $(seq 80); do [ -S "/tmp/.X11-unix/X$n" ] && break; sleep .1; done
    sleep .5
    DISPLAY=:$n "$bin" -o window.opacity=1.0 >"$w/log" 2>&1 & pids+=($!)
    mkdir -p "$w/out"
    DISPLAY=:$n TERMINAL_BINARY=$bin timeout 60 python3 -I "$here/screenshots/drive.py" ":$n" "$w/out" "$w/steps" || echo "$scene: FAILED"
    grep -q '^again' "$w/steps" || kill -0 "${pids[2]}" 2>/dev/null || { echo "$scene: the terminal is gone"; tail -5 "$w/log"; }
    for ((i = 2; i >= 0; i--)); do kill "${pids[i]}" 2>/dev/null; done
    # mutter's session outlives its launcher.
    pkill -f "mutter --headless.*wl-$n "
    fusermount3 -u "$XDG_RUNTIME_DIR/gvfs" 2>/dev/null
    wait 2>/dev/null
    for shot in "$w"/out/*.png; do [ -f "$shot" ] && cp "$shot" "$out/$scene-$(basename "$shot")"; done
}

n=${SCREENSHOT_DISPLAY:-60}
for scene in "${scenes[@]}"; do
    while [ "$(jobs -rp | wc -l)" -ge 6 ]; do sleep .2; done
    take "$n" "$scene" & n=$((n + 1))
done
wait
echo "$(ls "$out"/*.png | wc -l) pictures in $out"
