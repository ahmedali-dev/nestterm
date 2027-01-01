#!/usr/bin/env bash
# Build a NestTerm package for Arch Linux, in dist/. Run it as your own user,
# because makepkg refuses to work as root.
#
# Needs: base-devel cmake freetype2 fontconfig libxcb libxkbcommon rust
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
cargo build --release --locked

version="$(sed -n 's/^version = "\(.*\)"/\1/p' alacritty/Cargo.toml | head -n1)"
# Arch does not allow "-" in a version, and sorts "0.18.0dev" before "0.18.0".
version="${version//-/}"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cat > "$work/PKGBUILD" <<PKGBUILD
pkgname=nestterm
pkgver=$version
pkgrel=1
pkgdesc='Terminal with a command editor, blocks and tabs'
arch=('$(uname -m)')
license=('Apache-2.0')
depends=(fontconfig freetype2 gcc-libs glibc libglvnd libx11 libxcb libxcursor
         libxi libxkbcommon libxkbcommon-x11 libxrandr wayland)
options=(!strip !debug)

package() {
    "$ROOT/scripts/package-files.sh" "\$pkgdir"
    install -Dm644 "$ROOT/extra/completions/_nestterm" "\$pkgdir/usr/share/zsh/site-functions/_nestterm"
}
PKGBUILD

mkdir -p dist
# The libraries are needed to run it, not to pack it.
(cd "$work" && PKGDEST="$ROOT/dist" makepkg --force --nodeps)
echo "Install it with:  sudo pacman -U dist/nestterm-$version-1-$(uname -m).pkg.tar.zst"
