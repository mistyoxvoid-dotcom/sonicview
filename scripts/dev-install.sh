#!/usr/bin/env bash
# Builds this checkout and installs it as "SonicView Dev" (Linux), beside any
# released SonicView: ~/.local/bin/sonicview-dev plus an app launcher entry.
# Each run replaces the last one, as an update replaces the app. Running
# copies keep going; the new build starts next time it's opened.
#
# A binary named sonicview-dev is a development copy (sonicview_core::dev_copy):
# it keeps its own workspace (~/.local/share/sonicview-dev), never the real
# one, and never updates itself.
#
#   scripts/dev-install.sh            build with the fast profile and install
#   scripts/dev-install.sh --remove   take it away again (its workspace stays)
set -euo pipefail
cd "$(dirname "$0")/.."

BIN_DIR="${SONICVIEW_INSTALL_DIR:-$HOME/.local/bin}"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
APPS="$DATA/applications"
ICONS="$DATA/icons/hicolor"

refresh() {
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$APPS" || true
    command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t "$ICONS" 2>/dev/null || true
}

if [ "${1:-}" = "--remove" ]; then
    rm -f "$BIN_DIR/sonicview-dev" "$APPS/sonicview-dev.desktop" "$ICONS"/*/apps/sonicview-dev.svg
    refresh
    echo "Removed SonicView Dev"
    exit 0
fi

cargo build --profile fast -p sonicview

mkdir -p "$BIN_DIR" "$APPS" "$ICONS/scalable/apps"
# Replace, never write into, a running copy's file.
install -m 755 target/fast/sonicview "$BIN_DIR/.sonicview-dev.new"
mv -f "$BIN_DIR/.sonicview-dev.new" "$BIN_DIR/sonicview-dev"

# The same icon tinted magenta, to tell the dev copy apart: red and blue
# channels swapped, as the app does to its window icon (windows::dev_blue).
blue() {
    sed -e 's/#00F5D4/#F500D4/gI' -e 's/#12C7F5/#F5C712/gI' \
        -e 's/#2F8BFF/#FF2F8B/gI' -e 's/#050D18/#18050D/gI' "$1" >"$2.new"
    mv -f "$2.new" "$2"
    chmod 644 "$2"
}
blue packaging/linux/sonicview.svg "$ICONS/scalable/apps/sonicview-dev.svg"
# The full icon at a large size too: some docks take the largest sized icon
# over the scalable one, and would otherwise blow up the 24 px one.
mkdir -p "$ICONS/512x512/apps"
blue packaging/linux/sonicview.svg "$ICONS/512x512/apps/sonicview-dev.svg"
for s in 16 24; do
    mkdir -p "$ICONS/${s}x${s}/apps"
    blue "packaging/linux/sonicview-$s.svg" "$ICONS/${s}x${s}/apps/sonicview-dev.svg"
done

sed -e "s|^Name=SonicView$|Name=SonicView Dev|" \
    -e "s|^Exec=sonicview$|Exec=$BIN_DIR/sonicview-dev|" \
    -e "s|^Icon=sonicview$|Icon=sonicview-dev|" \
    -e "s|^StartupWMClass=sonicview$|StartupWMClass=sonicview-dev|" \
    -e "s|^Comment=.*|Comment=Development build of SonicView ($(git rev-parse --short HEAD)$(git diff --quiet HEAD || echo '+changes'))|" \
    packaging/linux/sonicview.desktop >"$APPS/.sonicview-dev.desktop.new"
mv -f "$APPS/.sonicview-dev.desktop.new" "$APPS/sonicview-dev.desktop"
chmod 644 "$APPS/sonicview-dev.desktop"
refresh

echo "Installed SonicView Dev to $BIN_DIR/sonicview-dev"
