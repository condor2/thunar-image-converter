#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SYSTEM_BIN="/usr/local/bin/thunar-image-converter"
MIN_RUST="1.92"
MIN_GTK="4.10"

if [[ ${EUID} -eq 0 ]]; then
    echo "Run this script as your normal desktop user, not as root." >&2
    echo "It asks for sudo only to copy the executable into /usr/local/bin." >&2
    exit 1
fi

UCA_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/Thunar/uca.xml"
LEGACY_BIN="$HOME/.local/bin/thunar-image-converter"
ARCH_PACKAGES="base-devel rust gtk4 imagemagick libjpeg-turbo libwebp libheif thunar"

hint_arch() {
    if command -v pacman >/dev/null 2>&1; then
        echo >&2
        echo "On Arch Linux install the required build/runtime packages with:" >&2
        echo "  sudo pacman -S --needed $ARCH_PACKAGES" >&2
    fi
}

if ! command -v sudo >/dev/null 2>&1; then
    echo "sudo is required to install the executable into /usr/local/bin." >&2
    exit 1
fi

missing=0
for cmd in cargo rustc pkg-config cc; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "Missing required command: $cmd" >&2
        missing=1
    fi
done

if command -v rustc >/dev/null 2>&1; then
    RUST_VERSION="$(rustc --version | awk '{print $2}')"
    if [[ "$(printf '%s\n%s\n' "$MIN_RUST" "$RUST_VERSION" | sort -V | head -n1)" != "$MIN_RUST" ]]; then
        echo "Rust $MIN_RUST or newer is required (found $RUST_VERSION)." >&2
        echo "Update it with 'rustup update' or your distribution's rust package." >&2
        missing=1
    else
        echo "Detected Rust: $RUST_VERSION"
    fi
fi

if command -v pkg-config >/dev/null 2>&1; then
    if pkg-config --exists "gtk4 >= $MIN_GTK"; then
        echo "Detected GTK: $(pkg-config --modversion gtk4)"
    else
        echo "GTK $MIN_GTK+ development files (gtk4.pc) were not found." >&2
        missing=1
    fi
fi

if [[ $missing -ne 0 ]]; then
    hint_arch
    exit 1
fi

if ! command -v magick >/dev/null 2>&1; then
    echo "ImageMagick 7 was not found: required executable 'magick' is missing from PATH." >&2
    if command -v pacman >/dev/null 2>&1; then
        echo >&2
        echo "Install it on Arch Linux with:" >&2
        echo "  sudo pacman -S --needed imagemagick" >&2
    fi
    exit 1
fi

MAGICK_VERSION="$(magick -version 2>/dev/null | head -n1 || true)"
if [[ -z "$MAGICK_VERSION" || "$MAGICK_VERSION" != *"ImageMagick 7"* ]]; then
    echo "The 'magick' command exists, but ImageMagick 7 could not be verified." >&2
    [[ -n "$MAGICK_VERSION" ]] && echo "Detected: $MAGICK_VERSION" >&2
    exit 1
fi
echo "Detected: $MAGICK_VERSION"

if command -v jpegtran >/dev/null 2>&1; then
    JPEGTRAN_VERSION="$(jpegtran -version 2>&1 | head -n1 || true)"
    echo "Detected jpegtran: $(command -v jpegtran)${JPEGTRAN_VERSION:+ ($JPEGTRAN_VERSION)}"
else
    echo "Warning: jpegtran was not found. Normal-orientation JPEG rotation will fall back to ImageMagick re-encoding." >&2
    echo "         EXIF/XMP-oriented JPEGs can still use the metadata-only lossless path when safe." >&2
    if command -v pacman >/dev/null 2>&1; then
        echo "         On Arch Linux install jpegtran with: sudo pacman -S --needed libjpeg-turbo" >&2
    fi
fi

# Smoke-test the core coders. This catches many policy.xml restrictions before
# the application is installed instead of failing later on the first image.
BIN_BACKUP=""
MAGICK_TEST_DIR="$(mktemp -d)"
cleanup() {
    rm -rf "${MAGICK_TEST_DIR:-}"
    if [[ -n "${BIN_BACKUP:-}" ]]; then
        rm -f "$BIN_BACKUP"
    fi
}
trap cleanup EXIT

for format in png jpg; do
    if ! magick -size 1x1 xc:white "$MAGICK_TEST_DIR/test.$format" >/dev/null 2>&1; then
        echo "ImageMagick cannot write $format files. Check its delegates/security policy (policy.xml)." >&2
        exit 1
    fi
done

# WebP, AVIF and HEIC remain optional; warn if unavailable or policy-blocked.
for format in webp avif heic; do
    if ! magick -size 1x1 xc:white "$MAGICK_TEST_DIR/test.$format" >/dev/null 2>&1; then
        echo "Warning: ImageMagick cannot currently write $format files (delegate or policy restriction)." >&2
        if command -v pacman >/dev/null 2>&1; then
            [[ "$format" == "webp" ]] && echo "         On Arch Linux make sure 'libwebp' is installed." >&2
            [[ "$format" == "avif" || "$format" == "heic" ]] && echo "         On Arch Linux make sure 'libheif' and an HEVC encoder are available." >&2
        fi
    fi
done

if ! command -v thunar >/dev/null 2>&1; then
    echo "Warning: Thunar was not found in PATH. The application will install, but the context-menu actions require Thunar." >&2
fi

echo "Building Thunar Image Converter..."
LOCKED=()
[[ -f "$ROOT_DIR/Cargo.lock" ]] && LOCKED=(--locked)
cargo build --release "${LOCKED[@]}" --manifest-path "$ROOT_DIR/Cargo.toml"

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
BUILT_BIN="$TARGET_DIR/release/thunar-image-converter"
if [[ ! -x "$BUILT_BIN" ]]; then
    echo "Build finished, but the executable was not found at $BUILT_BIN." >&2
    exit 1
fi

# Refuse before touching /usr/local/bin if the user's existing Thunar
# custom-action file cannot be handled safely. Legacy Thunar 1.8.x XML
# declarations are accepted and repaired during the actual write.
echo "Checking existing Thunar Custom Actions..."
"$BUILT_BIN" --uca check --uca-file "$UCA_FILE"

# Keep the previous system binary so a later UCA failure can be rolled back.
if [[ -e "$SYSTEM_BIN" ]]; then
    BIN_BACKUP="$(mktemp)"
    cp -p "$SYSTEM_BIN" "$BIN_BACKUP"
fi

rollback_binary() {
    echo "Rolling back $SYSTEM_BIN..." >&2
    if [[ -n "$BIN_BACKUP" && -f "$BIN_BACKUP" ]]; then
        sudo install -Dm755 "$BIN_BACKUP" "$SYSTEM_BIN"
    else
        sudo rm -f "$SYSTEM_BIN"
    fi
}

echo "Installing executable to $SYSTEM_BIN..."
sudo install -Dm755 "$BUILT_BIN" "$SYSTEM_BIN"

echo "Installing Thunar Custom Actions..."
if ! "$SYSTEM_BIN" --uca install --uca-file "$UCA_FILE" --binary "$SYSTEM_BIN"; then
    echo "Installing Thunar Custom Actions failed; the executable installation will be rolled back." >&2
    rollback_binary
    exit 1
fi

rm -f "$LEGACY_BIN"

echo
echo "Installed successfully:"
echo "  $SYSTEM_BIN"
echo "  custom actions in $UCA_FILE"
echo
echo "Test with:"
echo "  thunar-image-converter --help"
echo
echo "Restart Thunar to reload custom actions:"
echo "  thunar -q"
echo "  thunar &"
