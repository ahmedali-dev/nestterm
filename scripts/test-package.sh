#!/usr/bin/env bash
# Open the installed NestTerm on a hidden display and run a command in it.
# Needs xvfb-run, a software OpenGL driver (Mesa) and a monospace font.
set -euo pipefail

nestterm --version
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
export HOME="$work" LIBGL_ALWAYS_SOFTWARE=1
unset WAYLAND_DISPLAY

timeout 60 xvfb-run -a nestterm -e sh -c "echo opened > '$work/result'; sleep 1" >"$work/log" 2>&1 ||
    { cat "$work/log" >&2; echo "error: NestTerm did not run" >&2; exit 1; }
[ "$(cat "$work/result" 2>/dev/null)" = opened ] ||
    { cat "$work/log" >&2; echo "error: the command did not run" >&2; exit 1; }
echo "NestTerm opened a window and ran a command."
