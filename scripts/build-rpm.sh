#!/usr/bin/env bash
# Build an installable NestTerm RPM for this Fedora release.
#
#   ./scripts/build-rpm.sh             build, writes dist/nestterm-*.rpm
#   ./scripts/build-rpm.sh --no-deps   do not check or install packages
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

die() { echo "error: $*" >&2; exit 1; }
say() { echo "==> $*"; }

deps=1
for arg in "$@"; do
    case "$arg" in
        --no-deps) deps=0 ;;
        -h|--help) sed -n '2,/^set /{/^#/s/^# \{0,1\}//p;}' "${BASH_SOURCE[0]}"; exit 0 ;;
        *) die "unknown option: $arg (try --help)" ;;
    esac
done

if ! command -v rpmbuild >/dev/null; then
    if [ "$deps" -ne 1 ] || ! command -v dnf >/dev/null; then
        die "rpmbuild not found (package: rpm-build)"
    fi
    say "Installing rpm-build (sudo will ask for your password)"
    sudo dnf install -y rpm-build
fi

if [ "$deps" -eq 1 ]; then
    "$ROOT/scripts/build-fedora.sh"
else
    "$ROOT/scripts/build-fedora.sh" --no-deps
fi

cd "$ROOT"
binary="${CARGO_TARGET_DIR:-$ROOT/target}/release/nestterm"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' alacritty/Cargo.toml | head -n1)"
# RPM does not allow "-" in a version; "~" sorts a pre-release before the release.
version="${version//-/\~}"

# rpmbuild cannot cope with spaces or brackets in paths, so work elsewhere.
work="$(mktemp -d /tmp/nestterm-rpm.XXXXXX)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/SOURCES" "$work/SPECS"
install -m755 "$binary" "$work/SOURCES/nestterm"
cp extra/logo/nestterm/nestterm.svg "$work/SOURCES/NestTerm.svg"
cp extra/logo/nestterm/nestterm.png "$work/SOURCES/NestTerm.png"
# Simpler drawings, for sizes where the full one blurs.
for size in 16 24 32; do cp extra/logo/nestterm/nestterm-$size.png "$work/SOURCES/NestTerm-$size.png"; done
cp LICENSE-APACHE README-NEST.md "$work/SOURCES/"

cat > "$work/SOURCES/NestTerm.desktop" <<'DESKTOP_ENTRY'
[Desktop Entry]
Type=Application
Name=NestTerm
GenericName=Terminal
Comment=Terminal with a command editor, blocks and tabs
TryExec=nestterm
Exec=nestterm --class NestTerm
Icon=/usr/share/pixmaps/NestTerm.png
Terminal=false
Categories=System;TerminalEmulator;
StartupNotify=true
StartupWMClass=NestTerm
DESKTOP_ENTRY

# The libraries under Requires are loaded at run time, so RPM cannot detect them.
cat > "$work/SPECS/nestterm.spec" <<SPEC
%global debug_package %{nil}
%global _build_id_links none

Name:     nestterm
Version:  $version
Release:  1%{?dist}
Summary:  Terminal with a command editor, blocks and tabs
License:  Apache-2.0

Requires: fontconfig
Requires: freetype
Requires: libX11
Requires: libXcursor
Requires: libXi
Requires: libXrandr
Requires: libglvnd-egl
Requires: libglvnd-glx
Requires: libwayland-client
Requires: libwayland-cursor
Requires: libwayland-egl
Requires: libxcb
Requires: libxkbcommon
Requires: libxkbcommon-x11

%description
NestTerm is a terminal based on Alacritty, with a command editor,
output blocks, tabs and completion.

%prep

%install
install -Dm755 %{_sourcedir}/nestterm %{buildroot}%{_bindir}/nestterm
install -Dm644 %{_sourcedir}/NestTerm.desktop %{buildroot}%{_datadir}/applications/NestTerm.desktop
install -Dm644 %{_sourcedir}/NestTerm.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/NestTerm.svg
install -Dm644 %{_sourcedir}/NestTerm.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/NestTerm.png
install -Dm644 %{_sourcedir}/NestTerm-16.png %{buildroot}%{_datadir}/icons/hicolor/16x16/apps/NestTerm.png
install -Dm644 %{_sourcedir}/NestTerm-24.png %{buildroot}%{_datadir}/icons/hicolor/24x24/apps/NestTerm.png
install -Dm644 %{_sourcedir}/NestTerm-32.png %{buildroot}%{_datadir}/icons/hicolor/32x32/apps/NestTerm.png
install -Dm644 %{_sourcedir}/NestTerm.png %{buildroot}%{_datadir}/pixmaps/NestTerm.png
install -Dm644 %{_sourcedir}/LICENSE-APACHE %{buildroot}%{_datadir}/licenses/nestterm/LICENSE-APACHE
install -Dm644 %{_sourcedir}/README-NEST.md %{buildroot}%{_datadir}/doc/nestterm/README.md

%files
%license %{_datadir}/licenses/nestterm/LICENSE-APACHE
%doc %{_datadir}/doc/nestterm/README.md
%{_bindir}/nestterm
%{_datadir}/applications/NestTerm.desktop
%{_datadir}/icons/hicolor/scalable/apps/NestTerm.svg
%{_datadir}/icons/hicolor/16x16/apps/NestTerm.png
%{_datadir}/icons/hicolor/24x24/apps/NestTerm.png
%{_datadir}/icons/hicolor/32x32/apps/NestTerm.png
%{_datadir}/icons/hicolor/256x256/apps/NestTerm.png
%{_datadir}/pixmaps/NestTerm.png
SPEC

say "Packaging"
rpmbuild -bb --define "_topdir $work" "$work/SPECS/nestterm.spec" >"$work/rpmbuild.log" 2>&1 ||
    { cat "$work/rpmbuild.log" >&2; die "rpmbuild failed"; }

mkdir -p dist
rpms=("$work"/RPMS/*/nestterm-*.rpm)
cp "${rpms[0]}" dist/
package="$ROOT/dist/$(basename "${rpms[0]}")"
say "Wrote $package"
echo "Install it with:  sudo dnf install \"$package\""
if [ -f "$HOME/.local/share/applications/NestTerm.desktop" ]; then
    echo "Note: the menu entry in ~/.local overrides the package's. Remove it with:"
    echo "  \"$ROOT/scripts/build-fedora.sh\" --uninstall"
fi
