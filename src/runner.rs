// SPDX-License-Identifier: GPL-3.0-or-later
//! Parallel batch execution.
//!
//! Every job writes to a hidden staging file in the destination directory;
//! the final path is replaced with an atomic `rename(2)` only after a
//! successful result. Cancellation stops new work, terminates running child
//! processes (SIGTERM, then SIGKILL from the caller) and never commits a
//! partially written file.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use crate::fsutil;
use crate::i18n::{fill, tr};
use crate::jpeg;
use crate::magick;
use crate::plan::Job;

/// Progress notifications sent from worker threads.
#[derive(Debug)]
pub enum Event {
    Started,
    Finished(Outcome),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Committed; `warnings` are already prefixed with the file name.
    Succeeded { warnings: Vec<String> },
    /// Not committed; `error` is already prefixed with the file name.
    Failed { error: String },
    /// Stopped by a cancellation; nothing was committed.
    Canceled,
}

/// Aggregated batch result.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Summary {
    pub succeeded: usize,
    pub failed: usize,
    pub canceled: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl Summary {
    pub fn record(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Succeeded { warnings } => {
                self.succeeded += 1;
                self.warnings.extend(warnings);
            }
            Outcome::Failed { error } => {
                self.failed += 1;
                self.errors.push(error);
            }
            Outcome::Canceled => {}
        }
    }

    pub fn completed(&self) -> usize {
        self.succeeded + self.failed
    }
}

const MAX_STDERR_BYTES: u64 = 256 * 1024;
const STDERR_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Default)]
struct Control {
    canceled: bool,
    /// Running, not yet reaped children. Each one leads its own process
    /// group, which is signaled as a whole so ImageMagick delegates stop too.
    /// Signaling is safe: the PID/PGID cannot be reused before it is reaped.
    children: HashSet<libc::pid_t>,
}

struct Shared {
    jobs: Vec<Job>,
    next: AtomicUsize,
    control: Mutex<Control>,
    environment: Vec<(&'static str, String)>,
}

enum ProcessResult {
    FailedToStart,
    Canceled,
    Exited { success: bool, stderr: String },
}

pub struct Batch {
    shared: Arc<Shared>,
    workers: usize,
}

impl Batch {
    /// Starts `max_workers` (clamped to the job count) worker threads.
    /// The event channel closes when every worker has exited.
    pub fn start(jobs: Vec<Job>, max_workers: usize, events: async_channel::Sender<Event>) -> Batch {
        let workers = max_workers.clamp(1, jobs.len().max(1));
        let mut environment = Vec::new();
        if workers > 1 {
            // Parallelism is managed per process: keep every ImageMagick
            // child from creating its own OpenMP-sized thread pool.
            environment.push(("MAGICK_THREAD_LIMIT", "1".to_owned()));
            let memory = magick::parallel_memory_limit_mib(workers);
            if memory > 0 {
                environment.push(("MAGICK_MEMORY_LIMIT", format!("{memory}MiB")));
            }
        }

        let shared =
            Arc::new(Shared { jobs, next: AtomicUsize::new(0), control: Mutex::new(Control::default()), environment });

        for index in 0..workers {
            let shared = Arc::clone(&shared);
            let events = events.clone();
            let spawned =
                thread::Builder::new().name(format!("tic-worker-{index}")).spawn(move || shared.worker_loop(&events));
            if let Err(err) = spawned {
                eprintln!("thunar-image-converter: could not start worker thread: {err}");
            }
        }
        drop(events);
        Batch { shared, workers }
    }

    pub fn worker_count(&self) -> usize {
        self.workers
    }

    pub fn job_count(&self) -> usize {
        self.shared.jobs.len()
    }

    pub fn is_canceled(&self) -> bool {
        self.shared.lock().canceled
    }

    /// Stops new work and asks running children to terminate (SIGTERM).
    pub fn cancel(&self) {
        let mut control = self.shared.lock();
        control.canceled = true;
        signal_children(&control, libc::SIGTERM);
    }

    /// Forcefully stops children that ignored SIGTERM.
    pub fn kill_remaining(&self) {
        signal_children(&self.shared.lock(), libc::SIGKILL);
    }

    /// Removes every staging file (and ImageMagick sequence side file) of
    /// this batch. Committed outputs were already renamed away.
    pub fn cleanup_all_temporary_outputs(&self) {
        cleanup_temporary_outputs(self.shared.jobs.iter().map(|job| job.temporary_output.as_path()));
    }

    /// Runs a batch synchronously (used by tests and non-GUI callers).
    pub fn run_blocking(jobs: Vec<Job>, max_workers: usize) -> Summary {
        let (sender, receiver) = async_channel::unbounded();
        let batch = Batch::start(jobs, max_workers, sender);
        let mut summary = Summary::default();
        while let Ok(event) = receiver.recv_blocking() {
            if let Event::Finished(outcome) = event {
                summary.record(outcome);
            }
        }
        summary.canceled = batch.is_canceled();
        batch.cleanup_all_temporary_outputs();
        summary
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        let mut control = self.shared.lock();
        if !control.children.is_empty() {
            control.canceled = true;
            signal_children(&control, libc::SIGKILL);
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn is_canceled(&self) -> bool {
        self.lock().canceled
    }

    fn worker_loop(&self, events: &async_channel::Sender<Event>) {
        loop {
            if self.is_canceled() {
                break;
            }
            let index = self.next.fetch_add(1, Ordering::SeqCst);
            let Some(job) = self.jobs.get(index) else {
                break;
            };
            let _ = events.send_blocking(Event::Started);
            let outcome = self.process_job(job);
            let _ = events.send_blocking(Event::Finished(outcome));
        }
    }

    fn process_job(&self, job: &Job) -> Outcome {
        if self.is_canceled() {
            cleanup_temporary_output(&job.temporary_output);
            return Outcome::Canceled;
        }
        match job.metadata_rotation {
            Some(clockwise) => self.run_metadata_job(job, clockwise),
            None => self.run_command_job(job, false),
        }
    }

    fn run_metadata_job(&self, job: &Job, clockwise: bool) -> Outcome {
        let Ok(mut data) = fs::read(&job.input) else {
            return failure(job, tr("Could not read JPEG data."));
        };

        if jpeg::rewrite_orientation(&mut data, clockwise) == 0 {
            cleanup_temporary_output(&job.temporary_output);
            if job.fallback.is_some() {
                return self.run_command_job(job, true);
            }
            return failure(job, tr("JPEG EXIF Orientation could not be updated losslessly."));
        }

        if write_new_file(&job.temporary_output, &data).is_err() {
            cleanup_temporary_output(&job.temporary_output);
            return failure(job, tr("Could not write temporary JPEG data."));
        }
        self.commit(job, job.success_warning.as_deref())
    }

    fn run_command_job(&self, job: &Job, fallback: bool) -> Outcome {
        let hinted: Vec<OsString>;
        let (program, arguments) = match (&job.fallback, fallback) {
            (Some(spec), true) => (spec.program.as_path(), spec.arguments.as_slice()),
            _ => match job.jpeg_resize.and_then(|resize| resize.decode_arguments(&job.input)) {
                Some(hint) => {
                    // Decode options must precede the input file.
                    hinted = hint.into_iter().chain(job.arguments.iter().cloned()).collect();
                    (job.program.as_path(), hinted.as_slice())
                }
                None => (job.program.as_path(), job.arguments.as_slice()),
            },
        };

        match self.run_process(program, arguments) {
            ProcessResult::FailedToStart => {
                cleanup_temporary_output(&job.temporary_output);
                let canceled = self.is_canceled();
                if !canceled && !fallback && job.fallback.is_some() {
                    return self.run_command_job(job, true);
                }
                if canceled {
                    return Outcome::Canceled;
                }
                failure(job, tr("Could not start ImageMagick."))
            }
            ProcessResult::Canceled => {
                cleanup_temporary_output(&job.temporary_output);
                Outcome::Canceled
            }
            ProcessResult::Exited { success: true, .. } => {
                let warning = if fallback {
                    job.fallback.as_ref().map(|f| f.warning.as_str())
                } else {
                    job.success_warning.as_deref()
                };
                self.commit(job, warning)
            }
            ProcessResult::Exited { success: false, stderr } => {
                // jpegtran -perfect intentionally fails for dimensions that
                // cannot be transformed exactly; retry with the fallback.
                cleanup_temporary_output(&job.temporary_output);
                if !fallback && job.fallback.is_some() {
                    return self.run_command_job(job, true);
                }
                if stderr.is_empty() {
                    failure(job, tr("ImageMagick failed."))
                } else {
                    failure(job, &stderr)
                }
            }
        }
    }

    fn commit(&self, job: &Job, job_warning: Option<&str>) -> Outcome {
        if self.is_canceled() {
            cleanup_temporary_output(&job.temporary_output);
            return Outcome::Canceled;
        }
        match commit_temporary_output(job) {
            Ok(mut warnings) => {
                if let Some(warning) = job_warning.filter(|w| !w.is_empty()) {
                    warnings.push(warning.to_owned());
                }
                let name = fsutil::file_name_lossy(&job.input);
                Outcome::Succeeded { warnings: warnings.iter().map(|w| fill(tr("%1: %2"), &[&name, w])).collect() }
            }
            Err(error) => {
                cleanup_temporary_output(&job.temporary_output);
                failure(job, &error)
            }
        }
    }

    fn run_process(&self, program: &Path, arguments: &[OsString]) -> ProcessResult {
        let mut command = Command::new(program);
        command.args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).process_group(0);
        for (key, value) in &self.environment {
            command.env(key, value);
        }

        // Spawning and registering happen under the same lock as the cancel
        // flag, so no child can start after a cancellation sweep.
        let mut child = {
            let mut control = self.lock();
            if control.canceled {
                return ProcessResult::Canceled;
            }
            match command.spawn() {
                Ok(child) => {
                    control.children.insert(child.id() as libc::pid_t);
                    child
                }
                Err(_) => return ProcessResult::FailedToStart,
            }
        };
        let pid = child.id() as libc::pid_t;

        // Drain stderr concurrently so a chatty child can never block on a
        // full pipe. A grandchild that inherited the pipe must not stall the
        // worker after the child itself has exited, hence the bounded wait.
        let (stderr_sender, stderr_receiver) = std::sync::mpsc::channel();
        if let Some(mut stderr) = child.stderr.take() {
            thread::spawn(move || {
                let mut buffer = Vec::new();
                let _ = (&mut stderr).take(MAX_STDERR_BYTES).read_to_end(&mut buffer);
                let _ = stderr_sender.send(buffer);
                let _ = io::copy(&mut stderr, &mut io::sink());
            });
        }

        // Wait for exit without reaping, unregister, then reap: the PID can
        // never be recycled while it is still signalable from `cancel()`.
        wait_for_exit_without_reaping(pid);
        self.lock().children.remove(&pid);
        let status = child.wait();
        let stderr = stderr_receiver.recv_timeout(STDERR_GRACE).unwrap_or_default();

        if self.is_canceled() {
            return ProcessResult::Canceled;
        }
        ProcessResult::Exited {
            success: status.map(|s| s.success()).unwrap_or(false),
            stderr: String::from_utf8_lossy(&stderr).trim().to_owned(),
        }
    }
}

fn signal_children(control: &Control, signal: libc::c_int) {
    for &pid in &control.children {
        // SAFETY: `pid` is an unreaped child leading its own process group.
        unsafe { libc::kill(-pid, signal) };
    }
}

fn failure(job: &Job, message: &str) -> Outcome {
    Outcome::Failed { error: fill(tr("%1: %2"), &[&fsutil::file_name_lossy(&job.input), &message]) }
}

fn wait_for_exit_without_reaping(pid: libc::pid_t) {
    loop {
        // SAFETY: zeroed siginfo_t is a valid output buffer for waitid.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: plain syscall on our own child; WNOWAIT leaves it reapable.
        let rc = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT) };
        if rc == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return;
        }
    }
}

fn write_new_file(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(data)?;
    file.flush()
}

/// Atomically replaces `job.final_output` with the staging file. Existing
/// permissions, `user.*` xattrs and POSIX ACLs are preserved best-effort.
pub fn commit_temporary_output(job: &Job) -> Result<Vec<String>, String> {
    if !job.temporary_output.exists() {
        return Err(tr("The image processor reported success but did not create the output file.").to_owned());
    }

    let mut warnings = Vec::new();
    if let Ok(existing) = fs::metadata(&job.final_output) {
        let mode = existing.permissions().mode() & 0o777;
        if fs::set_permissions(&job.temporary_output, fs::Permissions::from_mode(mode)).is_err() {
            warnings.push(tr("Could not preserve existing file permissions.").to_owned());
        }
        if let Err(error) = fsutil::copy_extended_metadata(&job.final_output, &job.temporary_output) {
            warnings.push(fill(tr("Could not preserve existing file metadata: %1"), &[&error]));
        }
    }

    // rename(2) atomically replaces the destination on the same filesystem;
    // staging files always live in the destination directory.
    fs::rename(&job.temporary_output, &job.final_output)
        .map(|_| warnings)
        .map_err(|error| fill(tr("Could not atomically replace the output file: %1"), &[&fsutil::strerror(&error)]))
}

/// Removes a staging file and numeric sequence siblings (`name-0.ext`) that
/// ImageMagick may emit for multi-frame input. The staging name contains a
/// UUID, so matching siblings never belong to the user.
pub fn cleanup_temporary_output(path: &Path) {
    cleanup_temporary_outputs(std::iter::once(path));
}

/// Splits a file name into `(stem, extension-with-dot)`; a leading dot does
/// not start an extension.
fn split_stem(name: &[u8]) -> (&[u8], &[u8]) {
    match name.iter().rposition(|&b| b == b'.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, &[][..]),
    }
}

/// `(stem, extension-with-dot)` of a staging file name.
type StagedName = (Vec<u8>, Vec<u8>);

/// Batch form of [`cleanup_temporary_output`]: every destination directory
/// is listed once, however many staging files it holds.
pub fn cleanup_temporary_outputs<'a>(paths: impl IntoIterator<Item = &'a Path>) {
    let mut by_directory: HashMap<&Path, HashSet<StagedName>> = HashMap::new();
    for path in paths {
        let _ = fs::remove_file(path);
        let (Some(name), Some(directory)) = (path.file_name(), path.parent()) else {
            continue;
        };
        let (stem, extension) = split_stem(name.as_bytes());
        by_directory.entry(directory).or_default().insert((stem.to_vec(), extension.to_vec()));
    }

    for (directory, staged) in by_directory {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let entry_name = entry.file_name();
            let (base, extension) = split_stem(entry_name.as_bytes());
            // Also try the whole name as base, for staging files without an
            // extension whose siblings carry none either.
            let matches = [(base, extension), (entry_name.as_bytes(), &[][..])].into_iter().any(|(base, extension)| {
                let Some(dash) = base.iter().rposition(|&b| b == b'-') else {
                    return false;
                };
                let digits = &base[dash + 1..];
                !digits.is_empty()
                    && digits.iter().all(u8::is_ascii_digit)
                    && staged.contains(&(base[..dash].to_vec(), extension.to_vec()))
            });
            if matches && entry.path().symlink_metadata().map(|m| m.file_type().is_file()).unwrap_or(false) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tic-runner-{name}-{}", fsutil::random_uuid()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn job(dir: &Path, program: &str, args: &[&str]) -> Job {
        Job {
            input: dir.join("in.png"),
            program: PathBuf::from(program),
            arguments: args.iter().map(OsString::from).collect(),
            fallback: None,
            success_warning: None,
            metadata_rotation: None,
            jpeg_resize: None,
            temporary_output: dir.join(".thunar-image-converter-1-x.png"),
            final_output: dir.join("out.png"),
        }
    }

    #[test]
    fn sequence_siblings_are_removed() {
        let dir = scratch("siblings");
        let temp = dir.join(".thunar-image-converter-1-abc.avif");
        for name in [
            ".thunar-image-converter-1-abc.avif",
            ".thunar-image-converter-1-abc-0.avif",
            ".thunar-image-converter-1-abc-12.avif",
            ".thunar-image-converter-1-abc-x.avif",
            "user.avif",
        ] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        cleanup_temporary_output(&temp);
        let mut left: Vec<String> =
            fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [".thunar-image-converter-1-abc-x.avif", "user.avif"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn batch_cleanup_lists_each_directory_once_and_matches_exactly() {
        let dir = scratch("batch-cleanup");
        for name in [
            ".thunar-image-converter-1-a.png",
            ".thunar-image-converter-1-a-0.png",
            ".thunar-image-converter-1-a-1.webp",
            ".thunar-image-converter-1-b",
            ".thunar-image-converter-1-b-3",
            ".thunar-image-converter-1-b-3.png",
            ".thunar-image-converter-1-c-0.png",
            "photo-1.png",
        ] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        let staged = [dir.join(".thunar-image-converter-1-a.png"), dir.join(".thunar-image-converter-1-b")];
        cleanup_temporary_outputs(staged.iter().map(PathBuf::as_path));
        let mut left: Vec<String> =
            fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(
            left,
            [
                ".thunar-image-converter-1-a-1.webp",
                ".thunar-image-converter-1-b-3.png",
                ".thunar-image-converter-1-c-0.png",
                "photo-1.png"
            ]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn commit_preserves_permissions() {
        let dir = scratch("commit");
        let mut j = job(&dir, "true", &[]);
        fs::write(&j.final_output, b"old").unwrap();
        fs::set_permissions(&j.final_output, fs::Permissions::from_mode(0o640)).unwrap();
        fs::write(&j.temporary_output, b"new").unwrap();
        assert_eq!(commit_temporary_output(&j), Ok(vec![]));
        assert_eq!(fs::read(&j.final_output).unwrap(), b"new");
        assert_eq!(fs::metadata(&j.final_output).unwrap().permissions().mode() & 0o777, 0o640);
        j.temporary_output = dir.join("missing");
        assert!(commit_temporary_output(&j).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failing_process_reports_stderr_and_fallback_runs() {
        let dir = scratch("process");
        let temp = dir.join(".thunar-image-converter-1-x.png");
        let failing = job(&dir, "/bin/sh", &["-c", "echo broken >&2; exit 3"]);
        let summary = Batch::run_blocking(vec![failing.clone()], 1);
        assert_eq!(summary.failed, 1);
        assert!(summary.errors[0].ends_with("in.png: broken"), "{:?}", summary.errors);

        let mut with_fallback = failing;
        with_fallback.fallback = Some(crate::plan::Fallback {
            program: PathBuf::from("/bin/sh"),
            arguments: vec!["-c".into(), format!("echo ok > '{}'", temp.display()).into()],
            warning: "fell back".into(),
        });
        let summary = Batch::run_blocking(vec![with_fallback], 1);
        assert_eq!(summary.succeeded, 1, "{summary:?}");
        assert_eq!(summary.warnings, ["in.png: fell back"]);
        assert_eq!(fs::read_to_string(dir.join("out.png")).unwrap(), "ok\n");

        let missing = job(&dir, "/nonexistent/program", &[]);
        let summary = Batch::run_blocking(vec![missing], 1);
        assert_eq!(summary.errors.len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancel_terminates_children_without_commit() {
        let dir = scratch("cancel");
        let jobs: Vec<Job> = (0..6)
            .map(|i| {
                let mut j = job(&dir, "/bin/sh", &[]);
                j.temporary_output = dir.join(format!(".thunar-image-converter-1-{i}.png"));
                j.final_output = dir.join(format!("out{i}.png"));
                j.arguments =
                    vec!["-c".into(), format!("echo x > '{}'; exec sleep 30", j.temporary_output.display()).into()];
                j
            })
            .collect();
        let (sender, receiver) = async_channel::unbounded();
        let batch = Batch::start(jobs, 3, sender);
        let mut started = 0;
        let mut summary = Summary::default();
        while let Ok(event) = receiver.recv_blocking() {
            match event {
                Event::Started => {
                    started += 1;
                    if started == 3 {
                        thread::sleep(std::time::Duration::from_millis(200));
                        batch.cancel();
                    }
                }
                Event::Finished(outcome) => summary.record(outcome),
            }
        }
        batch.cleanup_all_temporary_outputs();
        assert_eq!(summary.completed(), 0);
        assert_eq!(started, 3);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "no staging or final files may remain");
        fs::remove_dir_all(dir).unwrap();
    }
}
