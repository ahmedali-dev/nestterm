#!/usr/bin/env bash
# Put the built program and its files under DIR, as the deb and Arch packages need them.
#
#   ./scripts/package-files.sh DIR
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ $# -eq 1 ] || { echo "usage: $0 DIR" >&2; exit 1; }
to="$1/usr"
cd "$ROOT"

install -Dm755 "${CARGO_TARGET_DIR:-$ROOT/target}/release/nestterm" "$to/bin/nestterm"
install -Dm644 extra/linux/Alacritty.desktop "$to/share/applications/NestTerm.desktop"
# The name by which the desktop matches windows to the menu entry.
sed -i 's/^Exec=nestterm$/Exec=nestterm --class NestTerm/' "$to/share/applications/NestTerm.desktop"
install -Dm644 extra/logo/nestterm/nestterm.svg "$to/share/icons/hicolor/scalable/apps/NestTerm.svg"
install -Dm644 extra/logo/nestterm/nestterm.png "$to/share/icons/hicolor/256x256/apps/NestTerm.png"
# Simpler drawings, for sizes where the full one blurs.
for size in 16 24 32; do
    install -Dm644 extra/logo/nestterm/nestterm-$size.png "$to/share/icons/hicolor/${size}x$size/apps/NestTerm.png"
done
install -Dm644 extra/completions/nestterm.bash "$to/share/bash-completion/completions/nestterm"
install -Dm644 extra/completions/nestterm.fish "$to/share/fish/vendor_completions.d/nestterm.fish"
install -Dm644 README-NEST.md "$to/share/doc/nestterm/README.md"
