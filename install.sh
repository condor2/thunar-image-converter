#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BUILD_DIR="$ROOT_DIR/build"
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

if [[ ${EUID} -ne 0 ]] && ! command -v sudo >/dev/null 2>&1; then
    echo "sudo is required to install the executable into /usr/local/bin." >&2
    exit 1
fi

missing=0
for cmd in cmake python3 c++; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "Missing required command: $cmd" >&2
        missing=1
    fi
done

# Check Qt itself rather than a distro package database.
qt6_widgets_found=0
if command -v pkg-config >/dev/null 2>&1 && pkg-config --exists 'Qt6Widgets >= 6.5'; then
    qt6_widgets_found=1
elif command -v qtpaths6 >/dev/null 2>&1; then
    qt_libdir="$(qtpaths6 --query QT_INSTALL_LIBS 2>/dev/null || true)"
    if [[ -n "$qt_libdir" && -f "$qt_libdir/cmake/Qt6/Qt6Config.cmake" ]]; then
        qt6_widgets_found=1
    fi
fi
if [[ $qt6_widgets_found -eq 0 ]]; then
    echo "Qt 6.5+ development files (Qt6::Widgets) were not found." >&2
    missing=1
fi

# Qt LinguistTools is needed at build time for the embedded Romanian translation.
# Different distributions expose the executable under different names. Arch Linux
# installs /usr/bin/lrelease6, while Qt also ships an unversioned lrelease in its
# own bindir. Accept all common layouts instead of assuming Debian-style names.
LRELEASE_BIN=""
for candidate in lrelease6 lrelease-qt6 lrelease; do
    if command -v "$candidate" >/dev/null 2>&1; then
        LRELEASE_BIN="$(command -v "$candidate")"
        break
    fi
done
if [[ -z "$LRELEASE_BIN" ]] && command -v qtpaths6 >/dev/null 2>&1; then
    qt_bindir="$(qtpaths6 --query QT_INSTALL_BINS 2>/dev/null || true)"
    if [[ -n "$qt_bindir" && -x "$qt_bindir/lrelease" ]]; then
        LRELEASE_BIN="$qt_bindir/lrelease"
    fi
fi
if [[ -z "$LRELEASE_BIN" ]]; then
    echo "Qt LinguistTools was not found: lrelease6/lrelease-qt6/lrelease is unavailable." >&2
    missing=1
else
    echo "Detected Qt lrelease: $LRELEASE_BIN"
fi

# Qt >= 6.5 commonly needs xcb-cursor when using the xcb platform plugin.
# This is a runtime dependency, not a build dependency, so never make the build
# fail because the installer is running over SSH/X forwarding or on another host.
if [[ "${XDG_SESSION_TYPE:-}" == "x11" || ( -n "${DISPLAY:-}" && -z "${WAYLAND_DISPLAY:-}" ) ]]; then
    xcb_cursor_found=0
    if command -v pkg-config >/dev/null 2>&1 && pkg-config --exists xcb-cursor; then
        xcb_cursor_found=1
    elif command -v ldconfig >/dev/null 2>&1 && ldconfig -p 2>/dev/null | grep -q 'libxcb-cursor\.so'; then
        xcb_cursor_found=1
    fi
    if [[ $xcb_cursor_found -eq 0 ]]; then
        echo "Warning: xcb-cursor runtime support was not found; Qt's xcb platform plugin may fail to load on X11." >&2
        if command -v pacman >/dev/null 2>&1; then
            echo "         On Arch Linux install it with: sudo pacman -S --needed xcb-util-cursor" >&2
        fi
    fi
fi

if [[ $missing -ne 0 ]]; then
    if command -v pacman >/dev/null 2>&1; then
        echo >&2
        echo "On Arch Linux install the required build/runtime packages with:" >&2
        echo "  sudo pacman -S --needed base-devel cmake qt6-base qt6-tools python imagemagick libjpeg-turbo libwebp libheif thunar" >&2
    fi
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

# WebP and AVIF remain optional; warn if either is unavailable or policy-blocked.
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

# Refuse early, before building or touching /usr/local/bin, if the user's
# existing Thunar custom-action file cannot be safely parsed. Legacy Thunar
# 1.8.x XML declarations are accepted and repaired during the actual write.
echo "Checking existing Thunar Custom Actions..."
if [[ ${EUID} -eq 0 ]]; then
    sudo -u "$TARGET_USER" env HOME="$TARGET_HOME" \
        python3 "$ROOT_DIR/scripts/uca-manager.py" check --file "$UCA_FILE"
else
    python3 "$ROOT_DIR/scripts/uca-manager.py" check --file "$UCA_FILE"
fi

JOBS=1
if command -v nproc >/dev/null 2>&1; then
    JOBS="$(nproc)"
fi

echo "Building Thunar Image Converter..."
cmake -S "$ROOT_DIR" -B "$BUILD_DIR" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr/local
cmake --build "$BUILD_DIR" -j"$JOBS"

if [[ ! -x "$BUILD_DIR/thunar-image-converter" ]]; then
    echo "Build finished, but the executable was not found." >&2
    exit 1
fi

# Keep the previous system binary so a later UCA failure can be rolled back.
if [[ -e "$SYSTEM_BIN" ]]; then
    BIN_BACKUP="$(mktemp)"
    cp -p "$SYSTEM_BIN" "$BIN_BACKUP"
fi

rollback_binary() {
    echo "Rolling back $SYSTEM_BIN..." >&2
    if [[ -n "$BIN_BACKUP" && -f "$BIN_BACKUP" ]]; then
        if [[ ${EUID} -eq 0 ]]; then
            install -Dm755 "$BIN_BACKUP" "$SYSTEM_BIN"
        else
            sudo install -Dm755 "$BIN_BACKUP" "$SYSTEM_BIN"
        fi
    else
        if [[ ${EUID} -eq 0 ]]; then
            rm -f "$SYSTEM_BIN"
        else
            sudo rm -f "$SYSTEM_BIN"
        fi
    fi
}

echo "Installing executable to $SYSTEM_BIN..."
if [[ ${EUID} -eq 0 ]]; then
    install -Dm755 "$BUILD_DIR/thunar-image-converter" "$SYSTEM_BIN"
else
    sudo install -Dm755 "$BUILD_DIR/thunar-image-converter" "$SYSTEM_BIN"
fi

echo "Installing Thunar Custom Actions..."
uca_ok=0
if [[ ${EUID} -eq 0 ]]; then
    if sudo -u "$TARGET_USER" env \
        HOME="$TARGET_HOME" \
        LANG="${LANG:-C.UTF-8}" \
        LC_MESSAGES="${LC_MESSAGES:-}" \
        python3 "$ROOT_DIR/scripts/uca-manager.py" install \
            --file "$UCA_FILE" --binary "$SYSTEM_BIN"; then
        uca_ok=1
    fi
else
    if python3 "$ROOT_DIR/scripts/uca-manager.py" install \
        --file "$UCA_FILE" --binary "$SYSTEM_BIN"; then
        uca_ok=1
    fi
fi

if [[ $uca_ok -ne 1 ]]; then
    echo "Installing Thunar Custom Actions failed; the executable installation will be rolled back." >&2
    rollback_binary
    if [[ -n "$BIN_BACKUP" ]]; then
        rm -f "$BIN_BACKUP"
        BIN_BACKUP=""
    fi
    exit 1
fi

if [[ -n "$BIN_BACKUP" ]]; then
    rm -f "$BIN_BACKUP"
    BIN_BACKUP=""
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
