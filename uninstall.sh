#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SYSTEM_BIN="/usr/local/bin/thunar-image-converter"

if [[ ${EUID} -eq 0 ]]; then
    if [[ -z "${SUDO_USER:-}" || "${SUDO_USER}" == "root" ]]; then
        echo "Run this script as your normal desktop user, not as root." >&2
        exit 1
    fi
    TARGET_USER="$SUDO_USER"
    TARGET_HOME="$(getent passwd "$TARGET_USER" | cut -d: -f6)"
else
    TARGET_USER="$(id -un)"
    TARGET_HOME="$HOME"
fi

UCA_FILE="$TARGET_HOME/.config/Thunar/uca.xml"
LEGACY_BIN="$TARGET_HOME/.local/bin/thunar-image-converter"

if ! command -v python3 >/dev/null 2>&1; then
    echo "python3 is required to remove only this application's Thunar actions safely." >&2
    exit 1
fi

echo "Removing Thunar Custom Actions..."
if [[ ${EUID} -eq 0 ]]; then
    sudo -u "$TARGET_USER" env HOME="$TARGET_HOME" \
        python3 "$ROOT_DIR/scripts/uca-manager.py" remove \
            --file "$UCA_FILE" --binary "$SYSTEM_BIN"
else
    python3 "$ROOT_DIR/scripts/uca-manager.py" remove \
        --file "$UCA_FILE" --binary "$SYSTEM_BIN"
fi

echo "Removing $SYSTEM_BIN..."
if [[ ${EUID} -eq 0 ]]; then
    rm -f "$SYSTEM_BIN"
else
    sudo rm -f "$SYSTEM_BIN"
fi
rm -f "$LEGACY_BIN"

echo
echo "Thunar Image Converter was removed."
echo "Restart Thunar to refresh the context menu:"
echo "  thunar -q"
echo "  thunar &"
