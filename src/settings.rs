// SPDX-License-Identifier: GPL-3.0-or-later
//! Persistent preferences stored in the same INI file the former Qt
//! `QSettings` implementation used:
//! `~/.config/ThunarImageConverter/thunar-image-converter.conf`.
//!
//! Only the subset of the QSettings INI dialect needed for plain strings,
//! integers and booleans is implemented, so settings saved by version 0.4.x
//! are picked up after upgrading.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const GENERAL: &str = "General";

#[derive(Debug, Clone, Default)]
pub struct Settings {
    path: Option<PathBuf>,
    sections: Vec<Section>,
}

#[derive(Debug, Clone)]
struct Section {
    name: String,
    entries: Vec<(String, String)>,
}

pub fn default_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("ThunarImageConverter").join("thunar-image-converter.conf"))
}

impl Settings {
    /// Loads the application settings (missing or unreadable files give an
    /// empty set; defaults are applied by the callers).
    pub fn load() -> Settings {
        match default_path() {
            Some(path) => Settings::load_from(&path),
            None => Settings::default(),
        }
    }

    pub fn load_from(path: &Path) -> Settings {
        let text = fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let mut settings = Settings::parse(&text);
        settings.path = Some(path.to_path_buf());
        settings
    }

    pub fn parse(text: &str) -> Settings {
        let mut settings = Settings::default();
        let mut current = GENERAL.to_owned();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                current = line[1..line.len() - 1].trim().to_owned();
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                let key = key.trim();
                if !key.is_empty() {
                    settings.insert(&current, key, unescape_value(value));
                }
            }
        }
        settings
    }

    fn split_key(key: &str) -> (&str, &str) {
        key.split_once('/').unwrap_or((GENERAL, key))
    }

    fn insert(&mut self, section: &str, key: &str, value: String) {
        let index = match self.sections.iter().position(|s| s.name == section) {
            Some(index) => index,
            None => {
                self.sections.push(Section { name: section.to_owned(), entries: Vec::new() });
                self.sections.len() - 1
            }
        };
        let entries = &mut self.sections[index].entries;
        match entries.iter_mut().find(|(k, _)| k == key) {
            Some(entry) => entry.1 = value,
            None => entries.push((key.to_owned(), value)),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        let (section, name) = Self::split_key(key);
        self.sections
            .iter()
            .find(|s| s.name == section)?
            .entries
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn string(&self, key: &str, default: &str) -> String {
        self.get(key).unwrap_or(default).to_owned()
    }

    /// `QVariant::toInt()` semantics: non-numeric text gives 0.
    pub fn int(&self, key: &str, default: i64) -> i64 {
        match self.get(key) {
            Some(value) => value.trim().parse().unwrap_or(0),
            None => default,
        }
    }

    /// `QVariant::toBool()` semantics for strings.
    pub fn bool(&self, key: &str, default: bool) -> bool {
        match self.get(key) {
            Some(value) => {
                let value = value.trim();
                !(value.is_empty() || value == "0" || value.eq_ignore_ascii_case("false"))
            }
            None => default,
        }
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let (section, name) = Self::split_key(key);
        let (section, name) = (section.to_owned(), name.to_owned());
        self.insert(&section, &name, value.into());
    }

    pub fn set_bool(&mut self, key: &str, value: bool) {
        self.set(key, if value { "true" } else { "false" });
    }

    pub fn set_int(&mut self, key: &str, value: i64) {
        self.set(key, value.to_string());
    }

    pub fn to_ini(&self) -> String {
        let mut out = String::new();
        for section in &self.sections {
            if section.entries.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push('[');
            out.push_str(&section.name);
            out.push_str("]\n");
            for (key, value) in &section.entries {
                out.push_str(key);
                out.push('=');
                out.push_str(&escape_value(value));
                out.push('\n');
            }
        }
        out
    }

    /// Writes the file atomically (temporary file + rename).
    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let directory = path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(directory)?;
        let temporary = directory.join(format!(
            ".{}.{}.tmp",
            path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
            std::process::id()
        ));
        let result = (|| {
            let mut file = fs::File::create(&temporary)?;
            file.write_all(self.to_ini().as_bytes())?;
            file.sync_all()?;
            fs::rename(&temporary, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}

/// Encodes a value like `QSettings` (quotes for `,;=` or edge spaces,
/// C-style escapes, `@` doubled to avoid confusion with variant markers).
pub fn escape_value(value: &str) -> String {
    let mut body = String::with_capacity(value.len() + 2);
    if value.starts_with('@') {
        body.push('@');
    }
    let mut needs_quotes = value.starts_with(' ') || value.ends_with(' ');
    let mut escape_next_if_hex = false;
    for ch in value.chars() {
        if matches!(ch, ';' | ',' | '=') {
            needs_quotes = true;
        }
        if escape_next_if_hex && ch.is_ascii_hexdigit() {
            body.push_str(&format!("\\x{:x}", ch as u32));
            continue;
        }
        escape_next_if_hex = false;
        match ch {
            '\0' => {
                body.push_str("\\0");
                escape_next_if_hex = true;
            }
            '\u{7}' => body.push_str("\\a"),
            '\u{8}' => body.push_str("\\b"),
            '\u{c}' => body.push_str("\\f"),
            '\n' => body.push_str("\\n"),
            '\r' => body.push_str("\\r"),
            '\t' => body.push_str("\\t"),
            '\u{b}' => body.push_str("\\v"),
            '"' => body.push_str("\\\""),
            '\\' => body.push_str("\\\\"),
            c if (c as u32) <= 0x1f || c == '\u{7f}' => {
                body.push_str(&format!("\\x{:x}", c as u32));
                escape_next_if_hex = true;
            }
            c => body.push(c),
        }
    }
    if needs_quotes {
        format!("\"{body}\"")
    } else {
        body
    }
}

/// Decodes a QSettings INI value (quoted or unquoted, with escapes).
pub fn unescape_value(raw: &str) -> String {
    let text = raw.trim();
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            // Quotes only group text; escaped quotes are handled below.
            '"' => {}
            '\\' => match chars.next() {
                Some('a') => out.push('\u{7}'),
                Some('b') => out.push('\u{8}'),
                Some('f') => out.push('\u{c}'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('v') => out.push('\u{b}'),
                Some('x') => {
                    let mut code = 0u32;
                    let mut digits = 0;
                    while let Some(d) = chars.peek().and_then(|c| c.to_digit(16)) {
                        if digits == 4 {
                            break;
                        }
                        code = code * 16 + d;
                        digits += 1;
                        chars.next();
                    }
                    if let Some(c) = char::from_u32(code) {
                        out.push(c);
                    }
                }
                Some(d @ '0'..='7') => {
                    let mut code = d.to_digit(8).unwrap_or(0);
                    for _ in 0..2 {
                        match chars.peek().and_then(|c| c.to_digit(8)) {
                            Some(v) => {
                                code = code * 8 + v;
                                chars.next();
                            }
                            None => break,
                        }
                    }
                    if let Some(c) = char::from_u32(code) {
                        out.push(c);
                    }
                }
                Some(other) => out.push(other),
                None => {}
            },
            c => out.push(c),
        }
    }
    match out.strip_prefix("@@") {
        Some(rest) => format!("@{rest}"),
        None => out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_qt_written_file() {
        let text = "[convert]\nformat=webp\nquality=85\nremoveMetadata=false\nsuffix=_converted\n\n\
                    [processing]\nparallelJobs=4\n\n[resize]\noutputDirectory=/home/u/My Pictures\n\
                    sameOutputFolder=true\nsuffix=\"_a, b\"\n";
        let s = Settings::parse(text);
        assert_eq!(s.string("convert/format", "x"), "webp");
        assert_eq!(s.int("convert/quality", 0), 85);
        assert!(!s.bool("convert/removeMetadata", true));
        assert_eq!(s.int("processing/parallelJobs", 1), 4);
        assert_eq!(s.string("resize/outputDirectory", ""), "/home/u/My Pictures");
        assert!(s.bool("resize/sameOutputFolder", false));
        assert_eq!(s.string("resize/suffix", ""), "_a, b");
        assert_eq!(s.int("missing/key", 7), 7);
    }

    #[test]
    fn roundtrip_special_values() {
        let mut s = Settings::default();
        for (i, value) in
            ["plain", " lead", "a,b;c=d", "quote\"back\\slash", "@at", "ăîșțâ", "tab\tnew\nline", ""].iter().enumerate()
        {
            s.set(&format!("group/k{i}"), *value);
        }
        s.set_bool("group/flag", true);
        s.set_int("rootkey", 3);
        let parsed = Settings::parse(&s.to_ini());
        for (i, value) in
            ["plain", " lead", "a,b;c=d", "quote\"back\\slash", "@at", "ăîșțâ", "tab\tnew\nline", ""].iter().enumerate()
        {
            assert_eq!(parsed.string(&format!("group/k{i}"), "?"), *value);
        }
        assert!(parsed.bool("group/flag", false));
        assert_eq!(parsed.int("rootkey", 0), 3);
        assert!(s.to_ini().contains("[General]\nrootkey=3"));
    }

    #[test]
    fn qt_bool_and_int_conversions() {
        let s = Settings::parse("[g]\na=true\nb=0\nc=False\nd=yes\ne=abc\n");
        assert!(s.bool("g/a", false));
        assert!(!s.bool("g/b", true));
        assert!(!s.bool("g/c", true));
        assert!(s.bool("g/d", false));
        assert_eq!(s.int("g/e", 5), 0);
    }
}
