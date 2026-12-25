// SPDX-License-Identifier: GPL-3.0-or-later
//! ImageMagick discovery, coder probing and staging-file housekeeping.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use regex::Regex;

use crate::fsutil;

pub const STAGING_PREFIX: &str = ".thunar-image-converter-";

pub fn executable() -> Option<PathBuf> {
    fsutil::find_executable("magick")
}

pub fn jpegtran() -> Option<PathBuf> {
    fsutil::find_executable("jpegtran")
}

fn normalized_coder(format: &str) -> String {
    let coder = format.trim().to_uppercase();
    match coder.as_str() {
        "JPG" | "JPE" | "JFIF" | "JIF" => "JPEG".to_owned(),
        "TIF" => "TIFF".to_owned(),
        "HEIF" => "HEIC".to_owned(),
        _ => coder,
    }
}

/// Probes whether the installed ImageMagick can write `format` by encoding a
/// 16×16 test image. Results are cached for the lifetime of the process.
pub fn can_write_format(format: &str) -> bool {
    static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let coder = normalized_coder(format);
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&known) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&coder) {
        return known;
    }
    let writable = executable().map(|program| probe_coder(&program, &coder)).unwrap_or(false);
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(coder, writable);
    writable
}

/// The formats of `formats` ImageMagick cannot write. Uncached coders are
/// probed concurrently: each probe is a separate `magick` process.
pub fn unwritable_formats(formats: &[String]) -> Vec<String> {
    let writable: Vec<bool> = thread::scope(|scope| {
        let probes: Vec<_> = formats.iter().map(|format| scope.spawn(move || can_write_format(format))).collect();
        probes.into_iter().map(|probe| probe.join().unwrap_or(false)).collect()
    });
    formats.iter().zip(writable).filter(|(_, ok)| !ok).map(|(format, _)| format.clone()).collect()
}

fn probe_coder(program: &Path, coder: &str) -> bool {
    let extension = match coder {
        "JPEG" => "jpg".to_owned(),
        "TIFF" => "tif".to_owned(),
        "HEIC" => "heic".to_owned(),
        other => other.to_lowercase(),
    };
    let directory = std::env::temp_dir().join(format!(
        "thunar-image-converter-probe-{}-{}",
        std::process::id(),
        fsutil::random_uuid()
    ));
    if fs::create_dir(&directory).is_err() {
        return false;
    }
    let output = directory.join(format!("probe.{extension}"));
    let mut target = std::ffi::OsString::from(format!("{coder}:"));
    target.push(output.as_os_str());

    let writable = match Command::new(program)
        .args(["-size", "16x16", "xc:white"])
        .arg(&target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => break status.success() && output.exists(),
                    Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break false;
                    }
                }
            }
        }
        Err(_) => false,
    };
    let _ = fs::remove_dir_all(&directory);
    writable
}

fn stale_pattern() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^\.thunar-image-converter-(\d+)-[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}(?:-\d+)?(?:\.[^/]+)?$",
        )
        .expect("valid staging regex")
    })
}

/// Removes staging files left behind by an interrupted earlier run.
///
/// Only regular files carrying this application's PID + UUID prefix, older
/// than 12 hours and owned by a process that no longer exists are deleted.
/// The optional `-N` part covers ImageMagick sequence side files.
pub fn cleanup_stale_temporary_outputs(directories: &[PathBuf]) {
    const MIN_AGE: Duration = Duration::from_secs(12 * 60 * 60);
    let now = SystemTime::now();

    for directory in fsutil::dedup_preserving_order(directories) {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with(STAGING_PREFIX) {
                continue;
            }
            let Ok(meta) = entry.path().symlink_metadata() else {
                continue;
            };
            if !meta.file_type().is_file() {
                continue;
            }
            let old_enough =
                meta.modified().ok().and_then(|m| now.duration_since(m).ok()).is_some_and(|age| age >= MIN_AGE);
            if !old_enough {
                continue;
            }
            let Some(captures) = stale_pattern().captures(name) else {
                continue;
            };
            let pid: i64 = captures[1].parse().unwrap_or(0);
            if !fsutil::process_is_alive(pid) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Conservative per-worker `MAGICK_MEMORY_LIMIT` in MiB (0 = unlimited).
///
/// Roughly half of physical RAM is left for the system; ImageMagick spills
/// its pixel cache to disk once the per-worker limit is reached.
pub fn parallel_memory_limit_mib(workers: usize) -> u64 {
    if workers <= 1 {
        return 0;
    }
    let Ok(meminfo) = fs::read_to_string("/proc/meminfo") else {
        return 0;
    };
    memory_limit_from_meminfo(&meminfo, workers)
}

pub fn memory_limit_from_meminfo(meminfo: &str, workers: usize) -> u64 {
    let total_kib: u64 = meminfo
        .lines()
        .find(|line| line.starts_with("MemTotal:"))
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    if total_kib == 0 {
        return 0;
    }
    let per_worker = (total_kib / 1024) / (workers.max(1) as u64 * 2);
    per_worker.clamp(128, 2048)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_limit() {
        let info = "MemTotal:       16384000 kB\nMemFree: 1 kB\n";
        assert_eq!(memory_limit_from_meminfo(info, 4), 2000);
        assert_eq!(memory_limit_from_meminfo(info, 64), 128);
        assert_eq!(memory_limit_from_meminfo("MemTotal: 999999999 kB", 2), 2048);
        assert_eq!(memory_limit_from_meminfo("", 2), 0);
    }

    #[test]
    fn stale_names() {
        let re = stale_pattern();
        assert!(re.is_match(".thunar-image-converter-123-0f8fad5b-d9cb-469f-a165-70867728950e.webp"));
        assert!(re.is_match(".thunar-image-converter-123-0f8fad5b-d9cb-469f-a165-70867728950e-2.avif"));
        assert!(re.is_match(".thunar-image-converter-1-0f8fad5b-d9cb-469f-a165-70867728950e"));
        assert!(!re.is_match(".thunar-image-converter-x-0f8fad5b-d9cb-469f-a165-70867728950e.webp"));
        assert!(!re.is_match(".thunar-image-converter-123-notauuid.webp"));
    }

    #[test]
    fn coder_normalization() {
        assert_eq!(normalized_coder("jpg"), "JPEG");
        assert_eq!(normalized_coder(" tif "), "TIFF");
        assert_eq!(normalized_coder("heif"), "HEIC");
        assert_eq!(normalized_coder("webp"), "WEBP");
    }
}
