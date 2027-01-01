#!/usr/bin/env bash
# Build a NestTerm package for this Ubuntu or Debian release, in dist/.
#
# Needs: build-essential cmake pkg-config libfreetype-dev libfontconfig-dev
#        libxcb1-dev libxkbcommon-dev dpkg-dev, and Rust.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
cargo build --release --locked

version="$(sed -n 's/^version = "\(.*\)"/\1/p' alacritty/Cargo.toml | head -n1)"
# "~" sorts a pre-release before the release.
version="${version//-/\~}-1"
arch="$(dpkg --print-architecture)"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
chmod 755 "$work"
package="$work/debian/nestterm"
scripts/package-files.sh "$package"
install -Dm644 extra/completions/_nestterm "$package/usr/share/zsh/vendor-completions/_nestterm"
install -Dm644 LICENSE-APACHE "$package/usr/share/doc/nestterm/copyright"

# Finds the linked libraries, and the oldest versions of them that will do.
printf 'Source: nestterm\n\nPackage: nestterm\nArchitecture: any\n' > "$work/debian/control"
linked="$(cd "$work" && dpkg-shlibdeps -O debian/nestterm/usr/bin/nestterm | sed 's/^shlibs:Depends=//')"
# These are loaded at run time, so the program does not name them.
loaded="libegl1, libgl1, libwayland-client0, libwayland-cursor0, libwayland-egl1, libx11-6,
 libx11-xcb1, libxcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libxrandr2"

mkdir -p "$package/DEBIAN"
cat > "$package/DEBIAN/control" <<CONTROL
Package: nestterm
Version: $version
Architecture: $arch
Maintainer: NestTerm <nestterm@localhost>
Section: x11
Priority: optional
Installed-Size: $(du -sk "$package/usr" | cut -f1)
Depends: $linked, $loaded
Provides: x-terminal-emulator
Description: Terminal with a command editor, blocks and tabs
 NestTerm is a terminal based on Alacritty, with a command editor,
 output blocks, tabs, panes and completion.
CONTROL

mkdir -p dist
file="dist/nestterm_${version}_$arch.deb"
dpkg-deb --root-owner-group --build "$package" "$file"
echo "Install it with:  sudo apt install ./$file"
