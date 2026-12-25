// SPDX-License-Identifier: GPL-3.0-or-later
//! Small filesystem helpers that mirror the Qt `QFileInfo`/`QDir` semantics
//! the original implementation relied on.

use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// Lexically normalizes a path like `QDir::cleanPath()`: removes `.`
/// components, duplicate separators and trailing separators, and resolves
/// `..` without touching the filesystem.
pub fn clean_path(path: &Path) -> PathBuf {
    let absolute = path.has_root();
    let mut parts: Vec<&OsStr> = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir | Component::Prefix(_) | Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(last) if *last != OsStr::new("..") => {
                    parts.pop();
                }
                _ if absolute => {}
                _ => parts.push(OsStr::new("..")),
            },
            Component::Normal(name) => parts.push(name),
        }
    }

    let mut result = if absolute { PathBuf::from("/") } else { PathBuf::new() };
    for part in parts {
        result.push(part);
    }
    if result.as_os_str().is_empty() && !path.as_os_str().is_empty() {
        result.push(".");
    }
    result
}

/// Absolute, lexically cleaned path (symbolic links are not resolved).
pub fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        clean_path(path)
    } else {
        let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        clean_path(&base.join(path))
    }
}

/// Canonical path when the target exists, otherwise the cleaned absolute path.
pub fn identity_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| absolute_path(path))
}

/// [`identity_path`] for many files: each parent directory is resolved
/// once, so a file costs a single `lstat` instead of one per path component.
#[derive(Default)]
pub struct IdentityCache {
    directories: std::collections::HashMap<PathBuf, Option<PathBuf>>,
}

impl IdentityCache {
    pub fn identity(&mut self, path: &Path) -> PathBuf {
        let path = absolute_path(path);
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return identity_path(&path);
        };
        match fs::symlink_metadata(&path) {
            // Missing: identity_path() falls back to the absolute path.
            Err(_) => path,
            Ok(meta) if meta.file_type().is_symlink() => identity_path(&path),
            Ok(_) => {
                let canonical_parent =
                    self.directories.entry(parent.to_path_buf()).or_insert_with(|| fs::canonicalize(parent).ok());
                match canonical_parent {
                    Some(directory) => directory.join(name),
                    None => identity_path(&path),
                }
            }
        }
    }
}

pub fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).map(|m| m.file_type().is_symlink()).unwrap_or(false)
}

/// Splits a file name at its last dot, exactly like `QFileInfo`:
/// `completeBaseName()` and `suffix()`. `".bashrc"` gives `("", "bashrc")`.
pub fn split_file_name(name: &OsStr) -> (OsString, OsString) {
    let bytes = name.as_bytes();
    match bytes.iter().rposition(|&b| b == b'.') {
        Some(dot) => (OsString::from_vec(bytes[..dot].to_vec()), OsString::from_vec(bytes[dot + 1..].to_vec())),
        None => (name.to_os_string(), OsString::new()),
    }
}

/// `QFileInfo::suffix()` of a path.
pub fn suffix_of(path: &Path) -> OsString {
    path.file_name().map(|n| split_file_name(n).1).unwrap_or_default()
}

pub fn file_name_lossy(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned())
}

pub fn concat_os(parts: &[&OsStr]) -> OsString {
    let mut out = OsString::new();
    for part in parts {
        out.push(part);
    }
    out
}

/// Searches `PATH` for an executable, like `QStandardPaths::findExecutable`.
pub fn find_executable(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let candidate = PathBuf::from(name);
        return is_executable_file(&candidate).then(|| absolute_path(&candidate));
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable_file(candidate))
        .map(|candidate| absolute_path(&candidate))
}

fn is_executable_file(path: &Path) -> bool {
    path.is_file() && access(path, libc::X_OK)
}

pub fn is_writable(path: &Path) -> bool {
    access(path, libc::W_OK)
}

fn access(path: &Path, mode: libc::c_int) -> bool {
    match CString::new(path.as_os_str().as_bytes()) {
        // SAFETY: `c_path` is a valid NUL-terminated string for the call.
        Ok(c_path) => unsafe { libc::access(c_path.as_ptr(), mode) == 0 },
        Err(_) => false,
    }
}

/// Link count of a regular file (1 for anything else).
pub fn hard_link_count(path: &Path) -> u64 {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => meta.nlink(),
        _ => 1,
    }
}

pub fn process_is_alive(pid: i64) -> bool {
    if pid <= 0 || pid > i64::from(libc::pid_t::MAX) {
        return false;
    }
    // SAFETY: signal 0 only performs the permission/existence check.
    if unsafe { libc::kill(pid as libc::pid_t, 0) } == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Random RFC 4122 version 4 UUID in lowercase hyphenated form.
pub fn random_uuid() -> String {
    let mut bytes = [0u8; 16];
    fill_random(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

fn fill_random(buffer: &mut [u8]) {
    let mut filled = 0;
    while filled < buffer.len() {
        // SAFETY: the pointer/length pair describes the unfilled tail of `buffer`.
        let read = unsafe { libc::getrandom(buffer[filled..].as_mut_ptr().cast(), buffer.len() - filled, 0) };
        if read > 0 {
            filled += read as usize;
        } else if io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            break;
        }
    }
    if filled < buffer.len() {
        if let Ok(mut file) = fs::File::open("/dev/urandom") {
            let _ = file.read_exact(&mut buffer[filled..]);
        }
    }
}

/// Preferred file extension detected from the file content (magic bytes),
/// used where Qt's `QMimeDatabase::MatchContent` was used before.
pub fn sniff_image_extension(path: &Path) -> Option<&'static str> {
    let mut header = [0u8; 64];
    let mut file = fs::File::open(path).ok()?;
    let mut len = 0;
    while len < header.len() {
        match file.read(&mut header[len..]) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    sniff_image_bytes(&header[..len])
}

pub fn sniff_image_bytes(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("png");
    }
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        return Some("gif");
    }
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Some("webp");
    }
    if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        return Some("tiff");
    }
    if data.starts_with(b"BM") && data.len() >= 14 {
        return Some("bmp");
    }
    if data.len() >= 12 && &data[4..8] == b"ftyp" {
        let box_size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
        let end = box_size.clamp(12, data.len());
        let major = &data[8..12];
        let compatible: Vec<&[u8]> =
            data.get(16..end).unwrap_or(&[]).as_chunks::<4>().0.iter().map(|c| &c[..]).collect();
        let has = |brand: &[u8]| major == brand || compatible.contains(&brand);
        if has(b"avif") || has(b"avis") {
            return Some("avif");
        }
        if [b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx"].iter().any(|b| major == *b) {
            return Some("heic");
        }
        if has(b"mif1") || has(b"msf1") {
            return Some("heif");
        }
    }
    None
}

pub fn is_jpeg_content(path: &Path) -> bool {
    sniff_image_extension(path) == Some("jpg")
}

/// Copies Linux `user.*` extended attributes and POSIX ACLs. Privileged
/// namespaces (`security.*`, `trusted.*`) are intentionally left alone.
pub fn copy_extended_metadata(source: &Path, destination: &Path) -> Result<(), String> {
    let src = CString::new(source.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let dst = CString::new(destination.as_os_str().as_bytes()).map_err(|e| e.to_string())?;

    // SAFETY: a null buffer with size 0 queries the required list length.
    let size = unsafe { libc::listxattr(src.as_ptr(), std::ptr::null_mut(), 0) };
    if size < 0 {
        let err = io::Error::last_os_error();
        return match err.raw_os_error() {
            Some(libc::ENOTSUP) | Some(libc::ENODATA) => Ok(()),
            _ => Err(strerror(&err)),
        };
    }
    if size == 0 {
        return Ok(());
    }

    let mut names = vec![0u8; size as usize];
    // SAFETY: `names` provides `names.len()` writable bytes.
    let actual = unsafe { libc::listxattr(src.as_ptr(), names.as_mut_ptr().cast(), names.len()) };
    if actual < 0 {
        return Err(strerror(&io::Error::last_os_error()));
    }
    names.truncate(actual as usize);

    for raw_name in names.split(|&b| b == 0).filter(|n| !n.is_empty()) {
        let wanted = raw_name.starts_with(b"user.")
            || raw_name == b"system.posix_acl_access"
            || raw_name == b"system.posix_acl_default";
        if !wanted {
            continue;
        }
        let name = CString::new(raw_name).map_err(|e| e.to_string())?;

        // SAFETY: size query with a null buffer.
        let value_size = unsafe { libc::getxattr(src.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        if value_size < 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ENODATA) {
                continue;
            }
            return Err(strerror(&err));
        }

        let mut value = vec![0u8; value_size as usize];
        if value_size > 0 {
            // SAFETY: `value` provides `value.len()` writable bytes.
            let read = unsafe { libc::getxattr(src.as_ptr(), name.as_ptr(), value.as_mut_ptr().cast(), value.len()) };
            if read < 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::ENODATA) {
                    continue;
                }
                return Err(strerror(&err));
            }
            value.truncate(read as usize);
        }

        let value_ptr = if value.is_empty() { std::ptr::null() } else { value.as_ptr().cast() };
        // SAFETY: all pointers are valid for the given lengths.
        if unsafe { libc::setxattr(dst.as_ptr(), name.as_ptr(), value_ptr, value.len(), 0) } != 0 {
            return Err(strerror(&io::Error::last_os_error()));
        }
    }
    Ok(())
}

/// The plain `strerror()` text of an OS error, without Rust's "(os error N)".
pub fn strerror(err: &io::Error) -> String {
    match err.raw_os_error() {
        Some(code) => {
            // SAFETY: strerror returns a pointer to a static or thread-local string.
            let ptr = unsafe { libc::strerror(code) };
            if ptr.is_null() {
                err.to_string()
            } else {
                // SAFETY: non-null NUL-terminated C string.
                unsafe { std::ffi::CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
            }
        }
        None => err.to_string(),
    }
}

/// Removes duplicates while preserving the first occurrence order
/// (`QStringList::removeDuplicates`).
/// Linear time, so it stays fast for batches with tens of thousands of files.
pub fn dedup_preserving_order<T: Eq + std::hash::Hash + Clone>(items: &[T]) -> Vec<T> {
    let mut seen: std::collections::HashSet<&T> = std::collections::HashSet::with_capacity(items.len());
    items.iter().filter(|item| seen.insert(*item)).cloned().collect()
}

/// File extensions (lowercase) handled by the Thunar actions and by folder
/// scanning.
pub const IMAGE_EXTENSIONS: [&str; 13] =
    ["jpg", "jpeg", "jpe", "jfif", "png", "webp", "avif", "tif", "tiff", "bmp", "gif", "heic", "heif"];

/// Whether the file name has one of [`IMAGE_EXTENSIONS`] (any letter case).
pub fn has_image_extension(path: &Path) -> bool {
    let extension = suffix_of(path);
    let Some(extension) = extension.to_str() else {
        return false;
    };
    IMAGE_EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(extension))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_cache_matches_identity_path() {
        let dir = std::env::temp_dir().join(format!("tic-identity-{}", random_uuid()));
        fs::create_dir_all(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("linked")).unwrap();
        fs::write(dir.join("real/a.jpg"), b"x").unwrap();
        std::os::unix::fs::symlink(dir.join("real/a.jpg"), dir.join("real/b.jpg")).unwrap();
        let mut cache = IdentityCache::default();
        for name in ["real/a.jpg", "linked/a.jpg", "real/b.jpg", "linked/b.jpg", "real/missing.jpg"] {
            let path = dir.join(name);
            assert_eq!(cache.identity(&path), identity_path(&path), "{name}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clean_path_matches_qdir() {
        assert_eq!(clean_path(Path::new("/a//b/./c/../d/")), PathBuf::from("/a/b/d"));
        assert_eq!(clean_path(Path::new("/../x")), PathBuf::from("/x"));
        assert_eq!(clean_path(Path::new("a/../../b")), PathBuf::from("../b"));
        assert_eq!(clean_path(Path::new("./")), PathBuf::from("."));
        assert_eq!(clean_path(Path::new("/")), PathBuf::from("/"));
    }

    #[test]
    fn split_name_like_qfileinfo() {
        let s = |n: &str| {
            let (a, b) = split_file_name(OsStr::new(n));
            (a.into_string().unwrap(), b.into_string().unwrap())
        };
        assert_eq!(s("photo.jpg"), ("photo".into(), "jpg".into()));
        assert_eq!(s("archive.tar.gz"), ("archive.tar".into(), "gz".into()));
        assert_eq!(s("README"), ("README".into(), "".into()));
        assert_eq!(s(".bashrc"), ("".into(), "bashrc".into()));
    }

    #[test]
    fn uuid_shape() {
        let id = random_uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert!(id.chars().all(|c| c == '-' || c.is_ascii_hexdigit()));
        assert_ne!(id, random_uuid());
    }

    #[test]
    fn sniffing() {
        assert_eq!(sniff_image_bytes(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(sniff_image_bytes(b"\x89PNG\r\n\x1a\n...."), Some("png"));
        assert_eq!(sniff_image_bytes(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        let mut avif = vec![0, 0, 0, 0x1c];
        avif.extend_from_slice(b"ftypavif\0\0\0\0avifmif1miaf");
        assert_eq!(sniff_image_bytes(&avif), Some("avif"));
        let mut heic = vec![0, 0, 0, 0x18];
        heic.extend_from_slice(b"ftypheic\0\0\0\0mif1heic");
        assert_eq!(sniff_image_bytes(&heic), Some("heic"));
        assert_eq!(sniff_image_bytes(b"hello"), None);
    }
}
