// SPDX-License-Identifier: GPL-3.0-or-later
//! Collecting the images inside selected folders.
//!
//! Folders are listed without following symbolic links to directories (no
//! loops, no surprises outside the selected tree). Hidden entries are
//! skipped, which also excludes this application's own staging files.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::fsutil;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScanResult {
    /// Image files, sorted by path.
    pub files: Vec<PathBuf>,
    /// Folders that could not be listed.
    pub unreadable: Vec<PathBuf>,
}

/// Collects the images in `folders` (absolute paths), descending into
/// subfolders when `recursive` is set. Directories whose canonical path is
/// in `exclude` (for example the output folder) are not entered.
pub fn collect_images(folders: &[PathBuf], recursive: bool, exclude: &[PathBuf]) -> ScanResult {
    let excluded: HashSet<PathBuf> = exclude.iter().filter_map(|p| fs::canonicalize(p).ok()).collect();
    let mut visited: HashSet<(u64, u64)> = HashSet::new();
    let mut result = ScanResult::default();
    let mut pending: Vec<PathBuf> = folders.to_vec();

    while let Some(directory) = pending.pop() {
        let Ok(meta) = fs::metadata(&directory) else {
            result.unreadable.push(directory);
            continue;
        };
        // Bind mounts or a folder selected twice are listed only once.
        if !visited.insert((meta.dev(), meta.ino())) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&directory) else {
            result.unreadable.push(directory);
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().as_encoded_bytes().first() == Some(&b'.') {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if file_type.is_dir() {
                let skip = !excluded.is_empty() && fs::canonicalize(&path).is_ok_and(|c| excluded.contains(&c));
                if recursive && !skip {
                    pending.push(path);
                }
            } else if fsutil::has_image_extension(&path)
                && (file_type.is_file() || (file_type.is_symlink() && path.is_file()))
            {
                result.files.push(path);
            }
        }
    }

    result.files.sort();
    result.unreadable.sort();
    result
}

/// Whether `path` lies inside one of `folders` (lexically).
pub fn is_inside(path: &Path, folders: &[PathBuf]) -> bool {
    folders.iter().any(|folder| path.starts_with(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_images_recursively_without_hidden_or_excluded_entries() {
        let root = std::env::temp_dir().join(format!("tic-scan-{}", fsutil::random_uuid()));
        for dir in ["sub/deeper", ".hidden", "out"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in [
            "a.jpg",
            "B.PNG",
            "notes.txt",
            ".thunar-image-converter-1-x.png",
            "sub/c.webp",
            "sub/deeper/d.tif",
            ".hidden/e.jpg",
            "out/f.jpg",
        ] {
            fs::write(root.join(file), b"x").unwrap();
        }
        std::os::unix::fs::symlink(&root, root.join("sub/loop")).unwrap();
        std::os::unix::fs::symlink(root.join("a.jpg"), root.join("link.jpg")).unwrap();

        let relative = |result: &ScanResult| -> Vec<String> {
            result.files.iter().map(|p| p.strip_prefix(&root).unwrap().to_string_lossy().into_owned()).collect()
        };

        let flat = collect_images(std::slice::from_ref(&root), false, &[]);
        assert_eq!(relative(&flat), ["B.PNG", "a.jpg", "link.jpg"]);

        let deep = collect_images(std::slice::from_ref(&root), true, &[root.join("out")]);
        assert_eq!(relative(&deep), ["B.PNG", "a.jpg", "link.jpg", "sub/c.webp", "sub/deeper/d.tif"]);
        assert!(deep.unreadable.is_empty());

        let missing = collect_images(&[root.join("missing")], true, &[]);
        assert_eq!(missing.unreadable, [root.join("missing")]);

        assert!(is_inside(&root.join("sub/c.webp"), std::slice::from_ref(&root)));
        assert!(!is_inside(Path::new("/elsewhere/c.webp"), std::slice::from_ref(&root)));
        fs::remove_dir_all(root).unwrap();
    }
}
