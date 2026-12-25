// SPDX-License-Identifier: GPL-3.0-or-later
//! Command-line parsing. Arguments are parsed before GTK is initialized, so
//! `--help`, `--version` and `--uca` work without a graphical session.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use crate::fsutil;
use crate::i18n::{fill, tr};
use crate::plan::Mode;
use crate::uca;

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    /// Run the dialog. `mode` is `None` when zero or several operations were
    /// given; that is reported graphically, like the Qt version did.
    Gui {
        mode: Option<Mode>,
        arguments: Vec<OsString>,
    },
    Uca {
        action: uca::Action,
        file: Option<PathBuf>,
        binary: Option<OsString>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub struct UsageError(pub String);

pub fn parse<I: IntoIterator<Item = OsString>>(args: I) -> Result<Command, UsageError> {
    let mut modes: Vec<Mode> = Vec::new();
    let mut positional: Vec<OsString> = Vec::new();
    let mut uca_action: Option<uca::Action> = None;
    let mut uca_file: Option<PathBuf> = None;
    let mut binary: Option<OsString> = None;
    let mut only_positional = false;

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let bytes = arg.as_bytes();
        if only_positional || !bytes.starts_with(b"-") || bytes == b"-" {
            positional.push(arg);
            continue;
        }
        if bytes == b"--" {
            only_positional = true;
            continue;
        }

        let text = arg.to_string_lossy().into_owned();
        let (name, inline_value) = match text.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_owned(), Some(OsString::from(v))),
            _ => (text.clone(), None),
        };
        let mut value = |option: &str| -> Result<OsString, UsageError> {
            if let Some(v) = inline_value.clone() {
                return Ok(v);
            }
            iter.next().ok_or_else(|| UsageError(fill(tr("Missing value after '%1'."), &[&option])))
        };

        match name.as_str() {
            "-h" | "--help" | "-?" | "--help-all" => return Ok(Command::Help),
            "-v" | "--version" => return Ok(Command::Version),
            "--resize" => modes.push(Mode::Resize),
            "--rotate-left" => modes.push(Mode::RotateLeft),
            "--rotate-right" => modes.push(Mode::RotateRight),
            "--convert" => modes.push(Mode::Convert),
            "--uca" => {
                let raw = value("--uca")?;
                let raw = raw.to_string_lossy().into_owned();
                uca_action = Some(uca::Action::parse(&raw).ok_or_else(|| {
                    UsageError(fill(tr("Invalid --uca action '%1'. Use check, install or remove."), &[&raw]))
                })?);
            }
            "--uca-file" => uca_file = Some(PathBuf::from(value("--uca-file")?)),
            "--binary" => binary = Some(value("--binary")?),
            _ => return Err(UsageError(fill(tr("Unknown option '%1'."), &[&text]))),
        }
    }

    if let Some(action) = uca_action {
        if !modes.is_empty() || !positional.is_empty() {
            return Err(UsageError(tr("--uca cannot be combined with image operations or files.").to_owned()));
        }
        return Ok(Command::Uca { action, file: uca_file, binary });
    }

    let mode = if modes.len() == 1 { Some(modes[0]) } else { None };
    Ok(Command::Gui { mode, arguments: positional })
}

/// Local files and folders given on the command line.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Inputs {
    pub files: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
}

impl Inputs {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.folders.is_empty()
    }
}

/// Turns positional arguments (paths or `file://` URLs) into absolute paths
/// of existing regular files and folders, removing exact duplicates.
pub fn local_inputs(arguments: &[OsString]) -> Inputs {
    let mut inputs = Inputs::default();
    let mut seen: HashSet<PathBuf> = HashSet::with_capacity(arguments.len());
    for argument in arguments {
        let candidate = match file_url_to_path(argument) {
            Some(path) => Some(path),
            None => {
                let path = PathBuf::from(argument);
                path.exists().then(|| fsutil::absolute_path(&path))
            }
        };
        let Some(path) = candidate else {
            continue;
        };
        let list = if path.is_file() {
            &mut inputs.files
        } else if path.is_dir() {
            &mut inputs.folders
        } else {
            continue;
        };
        if seen.insert(path.clone()) {
            list.push(path);
        }
    }
    inputs
}

/// Decodes `file:///path` and `file://localhost/path` URLs.
pub fn file_url_to_path(argument: &OsStr) -> Option<PathBuf> {
    let bytes = argument.as_bytes();
    let rest = bytes.strip_prefix(b"file://")?;
    let path = if rest.starts_with(b"/") { rest } else { rest.strip_prefix(b"localhost")? };
    if !path.starts_with(b"/") {
        return None;
    }
    let path = match path.iter().position(|&b| b == b'?' || b == b'#') {
        Some(end) => &path[..end],
        None => path,
    };
    let decoded = percent_decode(path)?;
    Some(fsutil::clean_path(&PathBuf::from(OsString::from_vec(decoded))))
}

fn percent_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%' {
            let hex = input.get(i + 1..i + 3)?;
            let value = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
            out.push(value);
            i += 3;
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    Some(out)
}

pub fn help_text() -> String {
    let rows: [(&str, &str); 9] = [
        ("-h, --help", tr("Displays help on commandline options.")),
        ("-v, --version", tr("Displays version information.")),
        ("--resize", tr("Open the resize dialog.")),
        ("--rotate-left", tr("Rotate images 90 degrees counter-clockwise.")),
        ("--rotate-right", tr("Rotate images 90 degrees clockwise.")),
        ("--convert", tr("Open the format conversion dialog.")),
        ("--uca <check|install|remove>", tr("Manage this application's Thunar Custom Actions (uca.xml).")),
        ("--uca-file <path>", tr("uca.xml to use with --uca (default: ~/.config/Thunar/uca.xml).")),
        ("--binary <path>", tr("Executable written into the actions (default: this program).")),
    ];
    let mut out = format!(
        "{} {} [options] [files...]\n{}\n\n{}\n",
        tr("Usage:"),
        crate::APP_NAME,
        tr("Batch image tools for Xfce Thunar"),
        tr("Options:")
    );
    for (option, description) in rows {
        out.push_str(&format!("  {option:<30} {description}\n"));
    }
    out.push_str(&format!(
        "\n{}\n  {:<30} {}\n",
        tr("Arguments:"),
        "files",
        tr("Image files, folders or file:// URLs.")
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn local_inputs_split_files_and_folders() {
        let dir = std::env::temp_dir().join(format!("tic-cli-{}", fsutil::random_uuid()));
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.jpg"), b"x").unwrap();
        let a = dir.join("a.jpg").into_os_string();
        let sub = dir.join("sub").into_os_string();
        let url = OsString::from(format!("file://{}", dir.join("a.jpg").display()));
        let missing = dir.join("missing.jpg").into_os_string();
        let inputs = local_inputs(&[a, sub.clone(), url, missing, sub]);
        assert_eq!(inputs.files, [dir.join("a.jpg")]);
        assert_eq!(inputs.folders, [dir.join("sub")]);
        assert!(!inputs.is_empty());
        assert!(local_inputs(&[]).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parses_modes_and_files() {
        assert_eq!(
            parse(args(&["--resize", "a.jpg", "b.png"])),
            Ok(Command::Gui { mode: Some(Mode::Resize), arguments: args(&["a.jpg", "b.png"]) })
        );
        assert_eq!(
            parse(args(&["--resize", "--convert", "a"])),
            Ok(Command::Gui { mode: None, arguments: args(&["a"]) })
        );
        assert_eq!(parse(args(&["--", "--resize"])), Ok(Command::Gui { mode: None, arguments: args(&["--resize"]) }));
        assert_eq!(parse(args(&["--help", "--bogus"])), Ok(Command::Help));
        assert!(parse(args(&["--bogus"])).is_err());
    }

    #[test]
    fn parses_uca() {
        assert_eq!(
            parse(args(&["--uca", "install", "--uca-file=/tmp/u.xml", "--binary", "/usr/bin/x"])),
            Ok(Command::Uca {
                action: uca::Action::Install,
                file: Some(PathBuf::from("/tmp/u.xml")),
                binary: Some(OsString::from("/usr/bin/x"))
            })
        );
        assert!(parse(args(&["--uca", "explode"])).is_err());
        assert!(parse(args(&["--uca"])).is_err());
        assert!(parse(args(&["--uca", "check", "--resize"])).is_err());
    }

    #[test]
    fn file_urls() {
        assert_eq!(
            file_url_to_path(OsStr::new("file:///home/u/My%20Photo.jpg")),
            Some(PathBuf::from("/home/u/My Photo.jpg"))
        );
        assert_eq!(file_url_to_path(OsStr::new("file://localhost/a/b.png")), Some(PathBuf::from("/a/b.png")));
        assert_eq!(file_url_to_path(OsStr::new("file://otherhost/a")), None);
        assert_eq!(file_url_to_path(OsStr::new("/plain/path")), None);
        assert_eq!(file_url_to_path(OsStr::new("file:///bad%zz")), None);
    }
}
