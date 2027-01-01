#!/usr/bin/env bash
# Build NestTerm on Fedora, and optionally install it for the current user.
#
#   ./scripts/build-fedora.sh              build only
#   ./scripts/build-fedora.sh --install    build, then add it to the app menu
#   ./scripts/build-fedora.sh --uninstall  remove what --install added
#   ./scripts/build-fedora.sh --no-deps    do not check or install packages
#
# Installs under ~/.local; set PREFIX to choose another place you can write to.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"
BIN="$PREFIX/bin/nestterm"
DESKTOP="$PREFIX/share/applications/NestTerm.desktop"
ICONS="$PREFIX/share/icons/hicolor"
MENU_ICON="$PREFIX/share/icons/NestTerm.png"

PACKAGES=(gcc gcc-c++ cmake git pkgconf-pkg-config freetype-devel
          fontconfig-devel libxcb-devel libxkbcommon-devel)

die() { echo "error: $*" >&2; exit 1; }
say() { echo "==> $*"; }

refresh_menus() {
    if command -v update-desktop-database >/dev/null; then
        update-desktop-database "$PREFIX/share/applications" || true
    fi
    if command -v gtk-update-icon-cache >/dev/null; then
        gtk-update-icon-cache -q -t "$ICONS" || true
    fi
    # KDE Plasma keeps its own cache of menu entries.
    if command -v kbuildsycoca6 >/dev/null; then
        kbuildsycoca6 >/dev/null 2>&1 || true
    fi
}

install=0 deps=1
for arg in "$@"; do
    case "$arg" in
        --install) install=1 ;;
        --no-deps) deps=0 ;;
        --uninstall)
            rm -f "$BIN" "$DESKTOP" "$ICONS/scalable/apps/NestTerm.svg" \
                "$ICONS"/{16x16,24x24,32x32,256x256}/apps/NestTerm.png "$MENU_ICON"
            refresh_menus
            say "Removed. Your settings in ~/.config/nestterm are untouched."
            exit 0 ;;
        -h|--help) sed -n '2,/^set /{/^#/s/^# \{0,1\}//p;}' "${BASH_SOURCE[0]}"; exit 0 ;;
        *) die "unknown option: $arg (try --help)" ;;
    esac
done

[ "$(uname -s)" = Linux ] || die "this script is for Fedora; on a Mac use build-macos.sh"
# A build server's container has no other user.
[ "$(id -u)" -ne 0 ] || [ -n "${CI:-}" ] || die "run it as your own user, not with sudo"

if [ "$deps" -eq 1 ]; then
    command -v dnf >/dev/null || die "dnf not found; on other systems use --no-deps"
    missing=()
    for package in "${PACKAGES[@]}"; do
        rpm -q --whatprovides "$package" >/dev/null 2>&1 || missing+=("$package")
    done
    command -v cargo >/dev/null || [ -x "$HOME/.cargo/bin/cargo" ] || missing+=(rust cargo)
    if [ "${#missing[@]}" -gt 0 ]; then
        say "Installing: ${missing[*]} (sudo will ask for your password)"
        sudo dnf install -y "${missing[@]}"
    fi
fi

# A rustup install is preferred over the system one.
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"
command -v cargo >/dev/null || die "cargo not found; install Rust from https://rustup.rs"

need="$(sed -n 's/^rust-version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml")"
have="$(rustc --version | awk '{print $2}')"
[ "$(printf '%s\n%s\n' "$need" "$have" | sort -V | head -n1)" = "$need" ] ||
    die "Rust $need or newer is needed, found $have (update with: rustup update)"

say "Building the release binary (the first build takes a while)"
cd "$ROOT"
cargo build --release --locked
built="${CARGO_TARGET_DIR:-$ROOT/target}/release/nestterm"
[ -x "$built" ] || die "no binary at $built"
say "Built $built"

[ "$install" -eq 1 ] || { echo "Run again with --install to add it to the app menu."; exit 0; }

say "Installing into $PREFIX"
# Named nestterm so it can sit beside Fedora's own alacritty package.
install -Dm755 "$built" "$BIN"
install -Dm644 extra/logo/nestterm/nestterm.svg "$ICONS/scalable/apps/NestTerm.svg"
install -Dm644 extra/logo/nestterm/nestterm.png "$ICONS/256x256/apps/NestTerm.png"
# Simpler drawings, for sizes where the full one blurs.
for size in 16 24 32; do
    install -Dm644 extra/logo/nestterm/nestterm-$size.png "$ICONS/${size}x$size/apps/NestTerm.png"
done
install -Dm644 extra/logo/nestterm/nestterm.png "$MENU_ICON"
mkdir -p "$(dirname "$DESKTOP")"
cat > "$DESKTOP" <<DESKTOP_ENTRY
[Desktop Entry]
Type=Application
Name=NestTerm
GenericName=Terminal
Comment=Terminal with a command editor, blocks and tabs
TryExec=$BIN
Exec="$BIN" --class NestTerm
Icon=$MENU_ICON
Terminal=false
Categories=System;TerminalEmulator;
StartupNotify=true
StartupWMClass=NestTerm
DESKTOP_ENTRY
refresh_menus

say "Done. Open NestTerm from the app menu, or run: $BIN"
case ":$PATH:" in
    *":$PREFIX/bin:"*) ;;
    *) echo "Note: $PREFIX/bin is not on your PATH." ;;
esac
