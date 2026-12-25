// SPDX-License-Identifier: GPL-3.0-or-later
//! Safe management of Thunar Custom Actions (`~/.config/Thunar/uca.xml`).
//!
//! Unrelated actions are preserved byte-for-byte. Only `<action>` entries
//! carrying this application's hidden `tic-…` unique ID or the legacy
//! description marker are removed. The XML is validated before and after
//! modification, a timestamped backup is created only when a change is
//! actually written (the five newest are kept), and writes are atomic.
//! Legacy Thunar 1.8.x files with the invalid declaration attribute order
//! are accepted and repaired when the file is modified.

use std::ffi::CString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;

use crate::i18n::{self, tr_in};

pub const MARKER: &str = "Thunar Image Converter managed action";
const XML_DECLARATION: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;
const BACKUPS_TO_KEEP: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Check,
    Install,
    Remove,
}

impl Action {
    pub fn parse(value: &str) -> Option<Action> {
        match value {
            "check" => Some(Action::Check),
            "install" => Some(Action::Install),
            "remove" => Some(Action::Remove),
            _ => None,
        }
    }
}

/// `$XDG_CONFIG_HOME/Thunar/uca.xml`, falling back to `~/.config`.
pub fn default_file() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("Thunar").join("uca.xml")
}

/// Runs a command and returns the process exit code
/// (0 = success, 2 = refused because of an unsafe/invalid file).
pub fn run(action: Action, file: &Path, binary: &str) -> i32 {
    let result = match action {
        Action::Check => check_file(file),
        Action::Install => install_actions(file, binary),
        Action::Remove => remove_actions(file),
    };
    match result {
        Ok(()) => 0,
        Err(UcaError::Refused(message)) => {
            eprintln!("{message}");
            2
        }
        Err(UcaError::Io(message)) => {
            eprintln!("{message}");
            1
        }
    }
}

#[derive(Debug)]
enum UcaError {
    Refused(String),
    Io(String),
}

fn io_error(path: &Path, err: io::Error) -> UcaError {
    UcaError::Io(format!("{}: {err}", path.display()))
}

pub fn patterns() -> String {
    crate::fsutil::IMAGE_EXTENSIONS
        .iter()
        .flat_map(|ext| [format!("*.{ext}"), format!("*.{}", ext.to_uppercase())])
        .collect::<Vec<_>>()
        .join(";")
}

fn declaration_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)\A\x{FEFF}?[ \t\r\n]*<\?xml\b.*?\?>[ \t\r\n]*").expect("valid regex"))
}

/// The XML body, tolerating Thunar 1.8.x's invalid declaration order.
pub fn without_xml_declaration(text: &str) -> &str {
    match declaration_regex().find(text) {
        Some(found) => &text[found.end()..],
        None => text,
    }
}

/// Every modified file is written with a standards-compliant declaration.
pub fn normalize_xml_declaration(text: &str) -> String {
    let body = without_xml_declaration(text).trim_start_matches(['\r', '\n']);
    format!("{XML_DECLARATION}\n{body}")
}

fn parse_options<'input>() -> roxmltree::ParsingOptions<'input> {
    roxmltree::ParsingOptions { allow_dtd: true, ..roxmltree::ParsingOptions::default() }
}

pub fn validate_xml(text: &str, path: &Path) -> Result<(), String> {
    let body = without_xml_declaration(text).trim_start_matches('\u{feff}');
    let document = roxmltree::Document::parse_with_options(body, parse_options())
        .map_err(|err| format!("Malformed XML in {}: {err}", path.display()))?;
    let root = document.root_element();
    let name = root.tag_name();
    if name.name() != "actions" || name.namespace().is_some() {
        let shown = match name.namespace() {
            Some(ns) => format!("{{{ns}}}{}", name.name()),
            None => name.name().to_owned(),
        };
        return Err(format!("Unexpected root element in {}: <{shown}> (expected <actions>)", path.display()));
    }
    Ok(())
}

/// Finds the `>` closing a tag, respecting quoted attribute values.
fn find_tag_end(text: &[u8], start: usize) -> Result<usize, String> {
    let mut quote: Option<u8> = None;
    for (offset, &ch) in text.iter().enumerate().skip(start + 1) {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == b'"' || ch == b'\'' => quote = Some(ch),
            None if ch == b'>' => return Ok(offset + 1),
            None => {}
        }
    }
    Err("unterminated XML tag".to_owned())
}

fn find_from(text: &str, needle: &str, from: usize) -> Option<usize> {
    text.get(from..)?.find(needle).map(|i| i + from)
}

/// Tag name of a start/end tag token (`</?\s*([^\s/>]+)`).
fn tag_name(token: &str) -> Option<&str> {
    let rest = token.strip_prefix('<')?;
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let rest = rest.trim_start();
    let end = rest.find(|c: char| c.is_whitespace() || c == '/' || c == '>').unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

/// Locates direct `<action>` children of the root without interpreting
/// comments, CDATA or processing instructions as markup. Each span includes
/// trailing indentation through at most one newline.
fn top_level_action_spans(text: &str) -> Result<Vec<(usize, usize)>, String> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut depth = 0usize;
    let mut action_start: Option<usize> = None;
    let mut i = 0usize;

    while let Some(lt) = find_from(text, "<", i) {
        let tail = &text[lt..];
        if tail.starts_with("<!--") {
            let end = find_from(text, "-->", lt + 4).ok_or("unterminated XML comment")?;
            i = end + 3;
            continue;
        }
        if tail.starts_with("<![CDATA[") {
            let end = find_from(text, "]]>", lt + 9).ok_or("unterminated CDATA section")?;
            i = end + 3;
            continue;
        }
        if tail.starts_with("<?") {
            let end = find_from(text, "?>", lt + 2).ok_or("unterminated processing instruction")?;
            i = end + 2;
            continue;
        }
        if tail.starts_with("<!") {
            i = find_tag_end(bytes, lt)?;
            continue;
        }

        let end = find_tag_end(bytes, lt)?;
        let token = &text[lt..end];
        let Some(name) = tag_name(token) else {
            i = end;
            continue;
        };
        let closing = token.starts_with("</");
        let self_closing = token.trim_end().ends_with("/>");

        if closing {
            if name == "action" && depth == 2 {
                if let Some(start) = action_start.take() {
                    let mut action_end = end;
                    while action_end < bytes.len() && matches!(bytes[action_end], b' ' | b'\t') {
                        action_end += 1;
                    }
                    if text[action_end..].starts_with("\r\n") {
                        action_end += 2;
                    } else if action_end < bytes.len() && bytes[action_end] == b'\n' {
                        action_end += 1;
                    }
                    spans.push((start, action_end));
                }
            }
            depth = depth.saturating_sub(1);
        } else if !self_closing {
            if name == "action" && depth == 1 {
                action_start = Some(lt);
            }
            depth += 1;
        }
        i = end;
    }
    Ok(spans)
}

fn child_text<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> &'a str {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name() == name)
        .and_then(|child| child.text())
        .unwrap_or("")
}

/// Removes managed actions; returns the new text and the number removed.
pub fn remove_managed_actions(text: &str) -> Result<(String, usize), String> {
    let mut managed = Vec::new();
    for (start, end) in top_level_action_spans(text)? {
        let block = text[start..end].trim();
        // The whole document was validated already; an individual block that
        // cannot be parsed is left untouched (fail closed).
        let Ok(document) = roxmltree::Document::parse_with_options(block, parse_options()) else {
            continue;
        };
        let action = document.root_element();
        let description = child_text(action, "description");
        let unique_id = child_text(action, "unique-id");
        if unique_id.starts_with("tic-") || description.starts_with(&format!("{MARKER}:")) {
            managed.push((start, end));
        }
    }

    if managed.is_empty() {
        return Ok((text.to_owned(), 0));
    }
    let mut result = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end) in &managed {
        result.push_str(&text[cursor..*start]);
        cursor = *end;
    }
    result.push_str(&text[cursor..]);
    Ok((result, managed.len()))
}

/// Normalizes whitespace at `</actions>` and optionally inserts blocks.
pub fn compose_document(text: &str, blocks: &[String]) -> Result<String, String> {
    const CLOSING: &str = "</actions>";
    let position = text.find(CLOSING).ok_or("closing </actions> tag is missing")?;
    let prefix = text[..position].trim_end();
    let suffix = text[position + CLOSING.len()..].trim_matches(['\r', '\n']);

    let mut pieces: Vec<&str> = vec![prefix];
    pieces.extend(blocks.iter().map(String::as_str));
    let mut result = pieces.join("\n");
    result.push('\n');
    result.push_str(CLOSING);
    if !suffix.is_empty() {
        result.push('\n');
        result.push_str(suffix);
    }
    result.push('\n');
    Ok(normalize_xml_declaration(&result))
}

pub struct Labels {
    pub submenu: &'static str,
    pub resize: &'static str,
    pub rotate_left: &'static str,
    pub rotate_right: &'static str,
    pub convert: &'static str,
    pub resize_folder: &'static str,
    pub convert_folder: &'static str,
    pub resize_desc: &'static str,
    pub rotate_left_desc: &'static str,
    pub rotate_right_desc: &'static str,
    pub convert_desc: &'static str,
    pub resize_folder_desc: &'static str,
    pub convert_folder_desc: &'static str,
}

/// Menu labels in the desktop language (`LC_ALL`, `LC_MESSAGES`, `LANG`),
/// taken from the same `po/*.po` catalogs as the interface.
pub fn labels(var: impl Fn(&str) -> Option<String>) -> Labels {
    let catalog = i18n::resolve_language(var, false, &i18n::available_languages()).and_then(i18n::catalog);
    Labels {
        submenu: tr_in(catalog, "Image Tools"),
        resize: tr_in(catalog, "Resize Images..."),
        rotate_left: tr_in(catalog, "Rotate Left 90°"),
        rotate_right: tr_in(catalog, "Rotate Right 90°"),
        convert: tr_in(catalog, "Convert Images..."),
        resize_folder: tr_in(catalog, "Resize Images in Folder..."),
        convert_folder: tr_in(catalog, "Convert Images in Folder..."),
        resize_desc: tr_in(catalog, "Resize the selected images."),
        rotate_left_desc: tr_in(catalog, "Rotate the selected images 90° counter-clockwise."),
        rotate_right_desc: tr_in(catalog, "Rotate the selected images 90° clockwise."),
        convert_desc: tr_in(catalog, "Convert the selected images to another format."),
        resize_folder_desc: tr_in(catalog, "Resize every image in the folder."),
        convert_folder_desc: tr_in(catalog, "Convert every image in the folder to another format."),
    }
}

/// `html.escape(s, quote=True)`.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            c => out.push(c),
        }
    }
    out
}

/// Quotes the executable for Thunar's shell-like command parsing when needed.
pub fn shell_quote(word: &str) -> String {
    let safe = !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+,:@%=".contains(c));
    if safe {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

pub struct ActionSpec<'a> {
    pub unique_id: String,
    pub icon: &'a str,
    pub name: &'a str,
    pub submenu: &'a str,
    pub command: String,
    pub description: &'a str,
    /// Shown for folders (and the folder background) instead of images.
    pub folders: bool,
}

pub fn action_xml(spec: &ActionSpec<'_>) -> String {
    format!(
        "<action>\n  <icon>{icon}</icon>\n  <name>{name}</name>\n  <submenu>{submenu}</submenu>\n  \
         <unique-id>{uid}</unique-id>\n  <command>{command}</command>\n  \
         <description>{MARKER}: {description}</description>\n  <range>*</range>\n  \
         <patterns>{patterns}</patterns>\n  <startup-notify/>\n  {target}\n</action>",
        icon = escape(spec.icon),
        name = escape(spec.name),
        submenu = escape(spec.submenu),
        uid = escape(&spec.unique_id),
        command = escape(&spec.command),
        description = escape(spec.description),
        patterns = if spec.folders { "*".to_owned() } else { escape(&patterns()) },
        target = if spec.folders { "<directories/>" } else { "<image-files/>" },
    )
}

/// Builds the managed actions: four for selected images, two for folders.
pub fn managed_action_blocks(binary: &str, base_id: u128, labels: &Labels) -> Vec<String> {
    let specs = [
        ("transform-scale", labels.resize, "--resize", labels.resize_desc, false),
        ("object-rotate-left", labels.rotate_left, "--rotate-left", labels.rotate_left_desc, false),
        ("object-rotate-right", labels.rotate_right, "--rotate-right", labels.rotate_right_desc, false),
        ("image-x-generic", labels.convert, "--convert", labels.convert_desc, false),
        ("transform-scale", labels.resize_folder, "--resize", labels.resize_folder_desc, true),
        ("image-x-generic", labels.convert_folder, "--convert", labels.convert_folder_desc, true),
    ];
    specs
        .iter()
        .enumerate()
        .map(|(index, (icon, name, flag, description, folders))| {
            action_xml(&ActionSpec {
                unique_id: format!("tic-{base_id}-{}", index + 1),
                icon,
                name,
                submenu: labels.submenu,
                command: format!("{} {flag} %F", shell_quote(binary)),
                description,
                folders: *folders,
            })
        })
        .collect()
}

/// Reads the file as text with universal newlines (like Python text mode).
fn read_text(path: &Path) -> Result<String, UcaError> {
    let bytes = fs::read(path).map_err(|e| io_error(path, e))?;
    let text = String::from_utf8(bytes).map_err(|_| {
        UcaError::Refused(format!("Refusing to modify Thunar config: {} is not valid UTF-8", path.display()))
    })?;
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

fn read_or_create(path: &Path) -> Result<String, UcaError> {
    if !path.exists() {
        return Ok(format!("{XML_DECLARATION}\n<actions>\n</actions>\n"));
    }
    read_text(path)
}

fn refuse(message: String) -> UcaError {
    UcaError::Refused(format!("Refusing to modify Thunar config: {message}"))
}

fn refuse_write(message: String) -> UcaError {
    UcaError::Refused(format!("Refusing to write invalid Thunar config: {message}"))
}

fn check_file(path: &Path) -> Result<(), UcaError> {
    let text = read_or_create(path)?;
    validate_xml(&text, path).map_err(refuse)?;
    if !without_xml_declaration(&text).contains("</actions>") {
        return Err(refuse("closing </actions> tag is missing".to_owned()));
    }
    Ok(())
}

fn install_actions(path: &Path, binary: &str) -> Result<(), UcaError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| io_error(parent, e))?;
    }
    let text = read_or_create(path)?;
    validate_xml(&text, path).map_err(refuse)?;

    let (text, removed) = remove_managed_actions(&text).map_err(refuse)?;
    let labels = labels(|name| std::env::var(name).ok());
    let base_id = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros()).unwrap_or(0);
    let blocks = managed_action_blocks(binary, base_id, &labels);

    let candidate = compose_document(&text, &blocks).map_err(refuse_write)?;
    validate_xml(&candidate, path).map_err(refuse_write)?;

    let saved = backup(path).map_err(|e| io_error(path, e))?;
    atomic_write(path, &candidate).map_err(|e| io_error(path, e))?;

    println!("Installed {} Thunar custom actions in {}", blocks.len(), path.display());
    if removed > 0 {
        println!("Replaced {removed} previous Thunar Image Converter action(s).");
    }
    if let Some(saved) = saved {
        println!("Backup: {}", saved.display());
    }
    Ok(())
}

fn remove_actions(path: &Path) -> Result<(), UcaError> {
    if !path.exists() {
        println!("No Thunar custom-actions file found at {}", path.display());
        return Ok(());
    }
    let original = read_text(path)?;
    validate_xml(&original, path).map_err(refuse)?;

    let (text, removed) = remove_managed_actions(&original).map_err(refuse)?;
    if removed == 0 {
        println!("Removed 0 Thunar Image Converter action(s). No changes were written.");
        return Ok(());
    }

    let candidate = compose_document(&text, &[]).map_err(refuse_write)?;
    validate_xml(&candidate, path).map_err(refuse_write)?;
    if candidate == original {
        println!("Removed {removed} Thunar Image Converter action(s). No file changes were required.");
        return Ok(());
    }

    let saved = backup(path).map_err(|e| io_error(path, e))?;
    atomic_write(path, &candidate).map_err(|e| io_error(path, e))?;
    println!("Removed {removed} Thunar Image Converter action(s).");
    if let Some(saved) = saved {
        println!("Backup: {}", saved.display());
    }
    Ok(())
}

fn local_timestamp() -> String {
    // SAFETY: time/localtime_r/strftime with properly sized local buffers.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return now.to_string();
        }
        let mut buffer = [0u8; 32];
        let format = CString::new("%Y%m%d-%H%M%S").expect("static format");
        let len = libc::strftime(buffer.as_mut_ptr().cast(), buffer.len(), format.as_ptr(), &tm);
        String::from_utf8_lossy(&buffer[..len]).into_owned()
    }
}

/// Timestamped copy next to the file; keeps the newest five backups.
fn backup(path: &Path) -> io::Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stamp = local_timestamp();
    let mut target = path.with_file_name(format!("{file_name}.thunar-image-converter-{stamp}.bak"));
    let mut n = 1;
    while target.exists() {
        target = path.with_file_name(format!("{file_name}.thunar-image-converter-{stamp}-{n}.bak"));
        n += 1;
    }
    // A fresh copy gets the current mtime, so retention is ordered by backup
    // creation time rather than by the age of uca.xml itself.
    fs::copy(path, &target)?;

    let prefix = format!("{file_name}.thunar-image-converter-");
    let mut backups: Vec<(i128, PathBuf)> = fs::read_dir(path.parent().unwrap_or(Path::new(".")))?
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(&prefix) && name.ends_with(".bak")
        })
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            Some((i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec()), entry.path()))
        })
        .collect();
    backups.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    for (_, old) in backups.into_iter().skip(BACKUPS_TO_KEEP) {
        let _ = fs::remove_file(old);
    }
    Ok(Some(target))
}

/// Writes through a temporary file in the same directory, fsyncs it, keeps
/// the existing permissions and atomically replaces the destination.
fn atomic_write(path: &Path, text: &str) -> io::Result<()> {
    let directory = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(directory)?;
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();

    let (temporary, mut file) = loop {
        let candidate = directory.join(format!("{file_name}.{}.tmp", &crate::fsutil::random_uuid()[..8]));
        match fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&candidate) {
            Ok(file) => break (candidate, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };

    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
        if let Ok(existing) = fs::metadata(path) {
            fs::set_permissions(&temporary, fs::Permissions::from_mode(existing.permissions().mode() & 0o7777))?;
        }
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    // Best effort: make the rename durable.
    if let Ok(c_dir) = CString::new(directory.as_os_str().as_bytes()) {
        // SAFETY: valid C string; the descriptor is closed right after fsync.
        unsafe {
            let fd = libc::open(c_dir.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC);
            if fd >= 0 {
                libc::fsync(fd);
                libc::close(fd);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEGACY: &str = "<?xml encoding=\"UTF-8\" version=\"1.0\"?>\n<actions>\n<action>\n\t<icon>utilities-terminal</icon>\n\t<name>Open Terminal Here</name>\n\t<unique-id>1600000000000000-1</unique-id>\n\t<command>exo-open --working-directory %f --launch TerminalEmulator</command>\n\t<description>Example for a custom action &amp; more</description>\n\t<patterns>*</patterns>\n\t<startup-notify/>\n\t<directories/>\n</action>\n<!-- <action><unique-id>tic-commented</unique-id></action> -->\n</actions>\n";

    fn english() -> Labels {
        labels(|_| None)
    }

    #[test]
    fn legacy_declaration_is_tolerated_and_repaired() {
        assert!(validate_xml(LEGACY, Path::new("uca.xml")).is_ok());
        let normalized = normalize_xml_declaration(LEGACY);
        assert!(normalized.starts_with(XML_DECLARATION));
        assert!(roxmltree::Document::parse(&normalized).is_ok());
    }

    #[test]
    fn install_then_remove_restores_unrelated_actions() {
        let blocks = managed_action_blocks("/usr/local/bin/thunar-image-converter", 42, &english());
        let installed = compose_document(LEGACY, &blocks).unwrap();
        validate_xml(&installed, Path::new("x")).unwrap();
        assert_eq!(installed.matches("<unique-id>tic-42-").count(), 6);
        assert_eq!(installed.matches("<image-files/>").count(), 4);
        assert_eq!(installed.matches("<directories/>").count(), 3, "two folder actions plus the unrelated one");
        assert!(installed.contains("Open Terminal Here"));
        assert!(installed.contains("tic-commented"), "comments are preserved");
        assert!(installed.contains("<command>/usr/local/bin/thunar-image-converter --rotate-left %F</command>"));

        let (removed_text, removed) = remove_managed_actions(&installed).unwrap();
        assert_eq!(removed, 6);
        let cleaned = compose_document(&removed_text, &[]).unwrap();
        assert_eq!(cleaned, normalize_xml_declaration(LEGACY));

        // Reinstall is idempotent in the number of managed actions.
        let (again, removed_again) = remove_managed_actions(&compose_document(&installed, &blocks).unwrap()).unwrap();
        assert_eq!(removed_again, 12);
        assert!(!again.contains("tic-42-"));
    }

    #[test]
    fn legacy_marker_is_recognized() {
        let doc = format!(
            "<actions>\n<action><unique-id>123</unique-id><description>{MARKER}: old</description></action>\n</actions>\n"
        );
        let (_, removed) = remove_managed_actions(&doc).unwrap();
        assert_eq!(removed, 1);
    }

    #[test]
    fn rejects_unexpected_documents() {
        assert!(validate_xml("<actions><action></actions>", Path::new("x")).is_err());
        assert!(validate_xml("<other/>", Path::new("x")).unwrap_err().contains("Unexpected root element"));
        assert!(compose_document("<actions/>", &[]).is_err());
    }

    #[test]
    fn escaping_and_labels() {
        assert_eq!(escape(r#"a&b<c>"d"'e"#), "a&amp;b&lt;c&gt;&quot;d&quot;&#x27;e");
        assert_eq!(shell_quote("/usr/local/bin/x"), "/usr/local/bin/x");
        assert_eq!(shell_quote("/home/a b/x"), "'/home/a b/x'");
        let ro = labels(|name| (name == "LANG").then(|| "ro_RO.UTF-8".to_owned()));
        assert_eq!(ro.submenu, "Instrumente imagini");
        assert_eq!(ro.convert_folder, "Convertește imaginile din folder...");
        let fr = labels(|name| (name == "LANG").then(|| "fr_BE.UTF-8".to_owned()));
        assert_eq!(fr.submenu, "Outils image");
        assert_eq!(fr.resize, "Redimensionner les images...");
        assert_eq!(english().submenu, "Image Tools");
        assert!(patterns().starts_with("*.jpg;*.JPG;*.jpeg;*.JPEG"));
    }

    #[test]
    fn file_level_install_and_remove() {
        let dir = std::env::temp_dir().join(format!("tic-uca-{}", crate::fsutil::random_uuid()));
        let file = dir.join("Thunar").join("uca.xml");
        assert!(install_actions(&file, "/usr/bin/tic").is_ok());
        let first = fs::read_to_string(&file).unwrap();
        assert_eq!(first.matches("<action>").count(), 6);
        assert!(first.contains("<name>Convert Images in Folder...</name>"));
        assert!(install_actions(&file, "/usr/bin/tic").is_ok());
        assert_eq!(fs::read_to_string(&file).unwrap().matches("<action>").count(), 6);
        assert!(remove_actions(&file).is_ok());
        assert_eq!(fs::read_to_string(&file).unwrap().matches("<action>").count(), 0);
        let backups = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".bak"))
            .count();
        assert_eq!(backups, 2);
        assert!(remove_actions(&file).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }
}
