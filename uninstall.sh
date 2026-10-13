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
# the hidden tic-... unique ID or the legacy description marker.
MANAGER=""
if [[ -x "$SYSTEM_BIN" ]]; then
    MANAGER="$SYSTEM_BIN"
elif [[ -x "$BUILT_BIN" ]]; then
    MANAGER="$BUILT_BIN"
else
    echo "No thunar-image-converter executable was found to remove the Thunar actions safely." >&2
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
