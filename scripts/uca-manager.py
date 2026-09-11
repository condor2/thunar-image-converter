#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later

import argparse
import html
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile
import time
import xml.etree.ElementTree as ET

MARKER = "Thunar Image Converter managed action"
XML_DECLARATION = '<?xml version="1.0" encoding="UTF-8"?>'
XML_DECL_RE = re.compile(r"^\ufeff?[ \t\r\n]*<\?xml\b.*?\?>[ \t\r\n]*", re.IGNORECASE | re.DOTALL)
SUPPORTED_EXTENSIONS = (
    "jpg", "jpeg", "jpe", "jfif", "png", "webp", "avif",
    "tif", "tiff", "bmp", "gif", "heic", "heif",
)
PATTERNS = ";".join(
    f"*.{ext}"
    for base in SUPPORTED_EXTENSIONS
    for ext in (base, base.upper())
)


def backup(path: Path, keep: int = 5) -> Path | None:
    if not path.exists():
        return None
    stamp = time.strftime("%Y%m%d-%H%M%S")
    target = path.with_name(path.name + f".thunar-image-converter-{stamp}.bak")
    n = 1
    while target.exists():
        target = path.with_name(path.name + f".thunar-image-converter-{stamp}-{n}.bak")
        n += 1
    shutil.copy2(path, target)
    # copy2 preserves the source mtime; reset it so retention is ordered by
    # backup creation time rather than by the age of uca.xml itself.
    os.utime(target, None)

    backups = sorted(
        path.parent.glob(path.name + ".thunar-image-converter-*.bak"),
        key=lambda item: item.stat().st_mtime_ns,
        reverse=True,
    )
    for old_backup in backups[keep:]:
        try:
            old_backup.unlink()
        except OSError:
            pass
    return target


def read_or_create(path: Path) -> str:
    if not path.exists():
        return XML_DECLARATION + "\n<actions>\n</actions>\n"
    return path.read_text(encoding="utf-8")


def without_xml_declaration(text: str) -> str:
    """Return the XML body, tolerating Thunar 1.8.x's invalid declaration order."""
    return XML_DECL_RE.sub("", text, count=1)


def normalize_xml_declaration(text: str) -> str:
    """Write every modified file with a standards-compliant XML declaration."""
    body = without_xml_declaration(text).lstrip("\r\n")
    return XML_DECLARATION + "\n" + body


def validate_xml(text: str, path: Path) -> None:
    # Parse only the body so legacy files created by Thunar 1.8.x with
    # '<?xml encoding="UTF-8" version="1.0"?>' remain repairable.
    body = without_xml_declaration(text)
    try:
        root = ET.fromstring(body)
    except ET.ParseError as exc:
        raise ValueError(f"Malformed XML in {path}: {exc}") from exc
    if root.tag != "actions":
        raise ValueError(f"Unexpected root element in {path}: <{root.tag}> (expected <actions>)")


def atomic_write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=path.name + ".", suffix=".tmp", dir=path.parent)
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="") as handle:
            handle.write(text)
            handle.flush()
            os.fsync(handle.fileno())
        if path.exists():
            shutil.copystat(path, tmp_path)
        os.replace(tmp_path, path)
    finally:
        if tmp_path.exists():
            tmp_path.unlink()


def _find_tag_end(text: str, start: int) -> int:
    """Find '>' while respecting quoted attribute values."""
    quote = None
    i = start + 1
    while i < len(text):
        ch = text[i]
        if quote:
            if ch == quote:
                quote = None
        elif ch in ('"', "'"):
            quote = ch
        elif ch == ">":
            return i + 1
        i += 1
    raise ValueError("unterminated XML tag")


def _top_level_action_spans(text: str) -> list[tuple[int, int]]:
    """Locate direct <action> children without interpreting comments or CDATA as markup."""
    spans: list[tuple[int, int]] = []
    depth = 0
    action_start: int | None = None
    i = 0

    while i < len(text):
        lt = text.find("<", i)
        if lt < 0:
            break

        if text.startswith("<!--", lt):
            end = text.find("-->", lt + 4)
            if end < 0:
                raise ValueError("unterminated XML comment")
            i = end + 3
            continue
        if text.startswith("<![CDATA[", lt):
            end = text.find("]]>", lt + 9)
            if end < 0:
                raise ValueError("unterminated CDATA section")
            i = end + 3
            continue
        if text.startswith("<?", lt):
            end = text.find("?>", lt + 2)
            if end < 0:
                raise ValueError("unterminated processing instruction")
            i = end + 2
            continue
        if text.startswith("<!", lt):
            i = _find_tag_end(text, lt)
            continue

        end = _find_tag_end(text, lt)
        token = text[lt:end]
        match = re.match(r"</?\s*([^\s/>]+)", token)
        if not match:
            i = end
            continue

        name = match.group(1)
        closing = token.startswith("</")
        self_closing = token.rstrip().endswith("/>")

        if closing:
            if name == "action" and depth == 2 and action_start is not None:
                action_end = end
                # Consume indentation/trailing whitespace through at most the
                # following newline so repeated remove/install cycles stay tidy.
                while action_end < len(text) and text[action_end] in " \t":
                    action_end += 1
                if text.startswith("\r\n", action_end):
                    action_end += 2
                elif action_end < len(text) and text[action_end] == "\n":
                    action_end += 1
                spans.append((action_start, action_end))
                action_start = None
            depth = max(0, depth - 1)
        elif not self_closing:
            if name == "action" and depth == 1:
                action_start = lt
            depth += 1

        i = end

    return spans


def remove_managed_actions(text: str) -> tuple[str, int]:
    spans = _top_level_action_spans(text)
    managed: list[tuple[int, int]] = []

    for start, end in spans:
        block = text[start:end].strip()
        try:
            action = ET.fromstring(block)
        except ET.ParseError:
            # The complete document was validated before this function is used;
            # if an individual span cannot be parsed, fail closed rather than
            # deleting text based on a regex match.
            continue
        description = action.findtext("description", default="") or ""
        unique_id = action.findtext("unique-id", default="") or ""
        if unique_id.startswith("tic-") or description.startswith(MARKER + ":"):
            managed.append((start, end))

    if not managed:
        return text, 0

    pieces: list[str] = []
    cursor = 0
    for start, end in managed:
        pieces.append(text[cursor:start])
        cursor = end
    pieces.append(text[cursor:])
    return "".join(pieces), len(managed)


def compose_document(text: str, blocks: list[str] | None = None) -> str:
    """Normalize whitespace at </actions> and optionally insert action blocks."""
    closing = "</actions>"
    pos = text.find(closing)
    if pos < 0:
        raise ValueError("closing </actions> tag is missing")

    prefix = text[:pos].rstrip()
    suffix = text[pos + len(closing):].strip("\r\n")

    pieces = [prefix]
    if blocks:
        pieces.extend(blocks)
    result = "\n".join(pieces) + "\n" + closing
    if suffix:
        result += "\n" + suffix
    result += "\n"
    return normalize_xml_declaration(result)


def labels() -> dict[str, str]:
    lang = (
        os.environ.get("LC_ALL")
        or os.environ.get("LC_MESSAGES")
        or os.environ.get("LANG")
        or ""
    ).lower()
    if lang.startswith("ro"):
        return {
            "submenu": "Instrumente imagini",
            "resize": "Redimensionează imaginile...",
            "rotate_left": "Rotește la stânga 90°",
            "rotate_right": "Rotește la dreapta 90°",
            "convert": "Convertește imaginile...",
            "resize_desc": "Redimensionează imaginile selectate.",
            "rotate_left_desc": "Rotește imaginile selectate cu 90° la stânga.",
            "rotate_right_desc": "Rotește imaginile selectate cu 90° la dreapta.",
            "convert_desc": "Convertește imaginile selectate în alt format.",
        }
    return {
        "submenu": "Image Tools",
        "resize": "Resize Images...",
        "rotate_left": "Rotate Left 90°",
        "rotate_right": "Rotate Right 90°",
        "convert": "Convert Images...",
        "resize_desc": "Resize the selected images.",
        "rotate_left_desc": "Rotate the selected images 90° counter-clockwise.",
        "rotate_right_desc": "Rotate the selected images 90° clockwise.",
        "convert_desc": "Convert the selected images to another format.",
    }


def action_xml(*, uid: str, icon: str, name: str, submenu: str, command: str, description: str) -> str:
    esc = html.escape
    return f"""<action>
  <icon>{esc(icon)}</icon>
  <name>{esc(name)}</name>
  <submenu>{esc(submenu)}</submenu>
  <unique-id>{esc(uid)}</unique-id>
  <command>{esc(command)}</command>
  <description>{MARKER}: {esc(description)}</description>
  <range>*</range>
  <patterns>{esc(PATTERNS)}</patterns>
  <startup-notify/>
  <image-files/>
</action>"""


def check_file(path: Path) -> int:
    text = read_or_create(path)
    try:
        validate_xml(text, path)
        if "</actions>" not in without_xml_declaration(text):
            raise ValueError("closing </actions> tag is missing")
    except ValueError as exc:
        print(f"Refusing to modify Thunar config: {exc}", file=sys.stderr)
        return 2
    return 0


def install_actions(path: Path, binary: str) -> int:
    path.parent.mkdir(parents=True, exist_ok=True)
    text = read_or_create(path)
    try:
        validate_xml(text, path)
    except ValueError as exc:
        print(f"Refusing to modify Thunar config: {exc}", file=sys.stderr)
        return 2

    text, removed = remove_managed_actions(text)
    tr = labels()
    base = int(time.time_ns() // 1000)
    specs = [
        ("transform-scale", tr["resize"], "--resize", tr["resize_desc"]),
        ("object-rotate-left", tr["rotate_left"], "--rotate-left", tr["rotate_left_desc"]),
        ("object-rotate-right", tr["rotate_right"], "--rotate-right", tr["rotate_right_desc"]),
        ("image-x-generic", tr["convert"], "--convert", tr["convert_desc"]),
    ]
    blocks = []
    for i, (icon, name, flag, desc) in enumerate(specs, 1):
        blocks.append(action_xml(
            uid=f"tic-{base}-{i}",
            icon=icon,
            name=name,
            submenu=tr["submenu"],
            command=f"{binary} {flag} %F",
            description=desc,
        ))

    try:
        candidate = compose_document(text, blocks)
        validate_xml(candidate, path)
    except ValueError as exc:
        print(f"Refusing to write invalid Thunar config: {exc}", file=sys.stderr)
        return 2

    saved = backup(path)
    atomic_write(path, candidate)

    print(f"Installed 4 Thunar custom actions in {path}")
    if removed:
        print(f"Replaced {removed} previous Thunar Image Converter action(s).")
    if saved:
        print(f"Backup: {saved}")
    return 0


def remove_actions(path: Path, binary: str) -> int:
    del binary  # Kept in the CLI for compatibility; removal is marker-based only.
    if not path.exists():
        print(f"No Thunar custom-actions file found at {path}")
        return 0

    text = path.read_text(encoding="utf-8")
    try:
        validate_xml(text, path)
    except ValueError as exc:
        print(f"Refusing to modify Thunar config: {exc}", file=sys.stderr)
        return 2

    text, removed = remove_managed_actions(text)
    if removed == 0:
        print("Removed 0 Thunar Image Converter action(s). No changes were written.")
        return 0

    try:
        candidate = compose_document(text)
        validate_xml(candidate, path)
    except ValueError as exc:
        print(f"Refusing to write invalid Thunar config: {exc}", file=sys.stderr)
        return 2

    original = path.read_text(encoding="utf-8")
    if candidate == original:
        print(f"Removed {removed} Thunar Image Converter action(s). No file changes were required.")
        return 0

    saved = backup(path)
    atomic_write(path, candidate)
    print(f"Removed {removed} Thunar Image Converter action(s).")
    if saved:
        print(f"Backup: {saved}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Install or remove Thunar Image Converter custom actions safely.")
    subparsers = parser.add_subparsers(dest="mode", required=True)

    check_parser = subparsers.add_parser("check", help="Validate an existing uca.xml without modifying it.")
    check_parser.add_argument("--file", required=True, type=Path)

    for mode in ("install", "remove"):
        mode_parser = subparsers.add_parser(mode)
        mode_parser.add_argument("--file", required=True, type=Path)
        mode_parser.add_argument("--binary", default="/usr/local/bin/thunar-image-converter")

    args = parser.parse_args()

    if args.mode == "check":
        return check_file(args.file)
    if args.mode == "install":
        return install_actions(args.file, args.binary)
    return remove_actions(args.file, args.binary)


if __name__ == "__main__":
    raise SystemExit(main())
