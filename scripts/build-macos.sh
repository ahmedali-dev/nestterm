#!/usr/bin/env bash
# Build NestTerm.app on macOS.
#
#   ./scripts/build-macos.sh               build dist/NestTerm.app for this Mac
#   ./scripts/build-macos.sh --install     also copy it to Applications
#   ./scripts/build-macos.sh --universal   one app for Apple silicon and Intel
#   ./scripts/build-macos.sh --dmg         also make dist/NestTerm.dmg
#
# Options can be combined.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TEMPLATE="$ROOT/extra/osx/Alacritty.app"
DIST="$ROOT/dist"
APP="$DIST/NestTerm.app"

die() { echo "error: $*" >&2; exit 1; }
say() { echo "==> $*"; }

# Plain variables only: macOS ships bash 3.2.
install=0 universal=0 dmg=0
for arg in "$@"; do
    case "$arg" in
        --install) install=1 ;;
        --universal) universal=1 ;;
        --dmg) dmg=1 ;;
        -h|--help) sed -n '2,/^set /{/^#/s/^# \{0,1\}//p;}' "${BASH_SOURCE[0]}"; exit 0 ;;
        *) die "unknown option: $arg (try --help)" ;;
    esac
done

[ "$(uname -s)" = Darwin ] || die "this script is for macOS; on Fedora use build-fedora.sh"
xcode-select -p >/dev/null 2>&1 || die "Command Line Tools missing; run: xcode-select --install"
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"
command -v cargo >/dev/null || die "cargo not found; install Rust from https://rustup.rs"

need="$(sed -n 's/^rust-version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml")"
have="$(rustc --version | awk '{print $2}')"
oldest="$(printf '%s\n%s\n' "$need" "$have" | sort -t. -k1,1n -k2,2n -k3,3n | head -n1)"
[ "$oldest" = "$need" ] || die "Rust $need or newer is needed, found $have (run: rustup update)"

cd "$ROOT"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-10.12}"
target="${CARGO_TARGET_DIR:-$ROOT/target}"

if [ "$universal" -eq 1 ]; then
    command -v rustup >/dev/null || die "--universal needs Rust from rustup"
    rustup target add x86_64-apple-darwin aarch64-apple-darwin
    for triple in x86_64-apple-darwin aarch64-apple-darwin; do
        say "Building for $triple"
        cargo build --release --locked --target "$triple"
    done
    mkdir -p "$target/release"
    built="$target/release/nestterm-universal"
    lipo -create -output "$built" \
        "$target/x86_64-apple-darwin/release/alacritty" \
        "$target/aarch64-apple-darwin/release/alacritty"
else
    say "Building the release binary (the first build takes a while)"
    cargo build --release --locked
    built="$target/release/alacritty"
fi
[ -x "$built" ] || die "no binary at $built"

say "Assembling $APP"
rm -rf "$APP"
mkdir -p "$DIST"
cp -R "$TEMPLATE" "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$built" "$APP/Contents/MacOS/alacritty"
rm -f "$APP/Contents/Resources/alacritty.icns"

# Its own name and identifier, so it does not clash with an installed Alacritty.
plist="$APP/Contents/Info.plist"
/usr/libexec/PlistBuddy \
    -c "Set :CFBundleName NestTerm" \
    -c "Set :CFBundleDisplayName NestTerm" \
    -c "Set :CFBundleIdentifier org.nestterm.NestTerm" \
    "$plist"

# Terminal definitions travel inside the app.
if command -v tic >/dev/null; then
    tic -xe alacritty,alacritty-direct -o "$APP/Contents/Resources" extra/alacritty.info ||
        echo "Note: terminfo was not compiled; the app will use xterm-256color."
fi

# Signed for this machine only; sharing it widely needs an Apple developer ID.
codesign --force --deep --sign - "$APP"
say "Created $APP"

if [ "$dmg" -eq 1 ]; then
    stage="$(mktemp -d)"
    cp -R "$APP" "$stage/"
    ln -s /Applications "$stage/Applications"
    hdiutil create "$DIST/NestTerm.dmg" -volname NestTerm -fs HFS+ \
        -srcfolder "$stage" -ov -format UDZO
    rm -rf "$stage"
    say "Created $DIST/NestTerm.dmg"
fi

if [ "$install" -eq 1 ]; then
    dest=/Applications
    [ -w "$dest" ] || dest="$HOME/Applications"
    mkdir -p "$dest"
    rm -rf "$dest/NestTerm.app"
    cp -R "$APP" "$dest/"
    say "Installed to $dest/NestTerm.app"
fi
