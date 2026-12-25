#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SYSTEM_BIN="/usr/local/bin/thunar-image-converter"

if [[ ${EUID} -eq 0 ]]; then
    echo "Run this script as your normal desktop user, not as root." >&2
    exit 1
fi

UCA_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/Thunar/uca.xml"
LEGACY_BIN="$HOME/.local/bin/thunar-image-converter"
BUILT_BIN="${CARGO_TARGET_DIR:-$ROOT_DIR/target}/release/thunar-image-converter"

# The executable itself removes only its own Thunar actions, identified by
# the hidden tic-... unique ID or the legacy description marker. Versions
# before 0.5.0 (C++/Qt) have no --uca option, so each candidate is checked.
supports_uca() {
    local help
    [[ -x "$1" ]] || return 1
    help="$("$1" --help 2>/dev/null </dev/null)" || return 1
    [[ "$help" == *"--uca"* ]]
}

MANAGER=""
for candidate in "$SYSTEM_BIN" "$BUILT_BIN"; do
    if supports_uca "$candidate"; then
        MANAGER="$candidate"
        break
    fi
done
if [[ -z "$MANAGER" ]] && command -v cargo >/dev/null 2>&1; then
    echo "Building the Thunar action manager..."
    cargo build --release --manifest-path "$ROOT_DIR/Cargo.toml"
    supports_uca "$BUILT_BIN" && MANAGER="$BUILT_BIN"
fi
if [[ -z "$MANAGER" ]]; then
    echo "No thunar-image-converter 0.5.0+ executable was found to remove the Thunar actions safely." >&2
    echo "Build it first with: cargo build --release" >&2
    exit 1
fi

echo "Removing Thunar Custom Actions..."
"$MANAGER" --uca remove --uca-file "$UCA_FILE"

echo "Removing $SYSTEM_BIN..."
sudo rm -f "$SYSTEM_BIN"
rm -f "$LEGACY_BIN"

echo
echo "Thunar Image Converter was removed."
echo "Restart Thunar to refresh the context menu:"
echo "  thunar -q"
echo "  thunar &"
