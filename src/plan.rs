// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure batch planning: output naming, ImageMagick arguments, conflict
//! analysis and job construction. Nothing here touches the user interface.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::fsutil;
use crate::i18n::tr;
use crate::jpeg;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Resize,
    RotateLeft,
    RotateRight,
    Convert,
}

impl Mode {
    pub fn is_rotation(self) -> bool {
        matches!(self, Mode::RotateLeft | Mode::RotateRight)
    }

    /// Resize and Convert can write to a separate output folder.
    pub fn has_output_folder(self) -> bool {
        matches!(self, Mode::Resize | Mode::Convert)
    }

    pub fn default_suffix(self) -> &'static str {
        match self {
            Mode::Resize => "_resized",
            Mode::RotateLeft | Mode::RotateRight => "_rotated",
            Mode::Convert => "_converted",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeMode {
    Width,
    Height,
    Fit,
}

impl ResizeMode {
    pub const ALL: [ResizeMode; 3] = [ResizeMode::Width, ResizeMode::Height, ResizeMode::Fit];

    pub fn key(self) -> &'static str {
        match self {
            ResizeMode::Width => "width",
            ResizeMode::Height => "height",
            ResizeMode::Fit => "fit",
        }
    }

    pub fn from_key(key: &str) -> Option<ResizeMode> {
        Self::ALL.into_iter().find(|m| m.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            ResizeMode::Width => tr("By width (height automatic)"),
            ResizeMode::Height => tr("By height (width automatic)"),
            ResizeMode::Fit => tr("Fit inside width × height"),
        }
    }

    pub fn uses_width(self) -> bool {
        matches!(self, ResizeMode::Width | ResizeMode::Fit)
    }

    pub fn uses_height(self) -> bool {
        matches!(self, ResizeMode::Height | ResizeMode::Fit)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    Webp,
    Avif,
    Jpeg,
    Png,
}

impl OutputFormat {
    pub const ALL: [OutputFormat; 4] = [OutputFormat::Webp, OutputFormat::Avif, OutputFormat::Jpeg, OutputFormat::Png];

    /// Settings key and output file extension.
    pub fn key(self) -> &'static str {
        match self {
            OutputFormat::Webp => "webp",
            OutputFormat::Avif => "avif",
            OutputFormat::Jpeg => "jpg",
            OutputFormat::Png => "png",
        }
    }

    pub fn from_key(key: &str) -> Option<OutputFormat> {
        Self::ALL.into_iter().find(|f| f.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            OutputFormat::Webp => "WebP",
            OutputFormat::Avif => "AVIF",
            OutputFormat::Jpeg => "JPEG",
            OutputFormat::Png => "PNG",
        }
    }

    pub fn uses_quality(self) -> bool {
        self != OutputFormat::Png
    }

    /// JPEG, ordinary PNG and AVIF are written as single images: only frame
    /// 0 of animated GIFs or multi-page TIFFs is used.
    pub fn single_frame(self) -> bool {
        matches!(self, OutputFormat::Jpeg | OutputFormat::Png | OutputFormat::Avif)
    }
}

/// A snapshot of every option shown in the dialog.
#[derive(Clone, Debug)]
pub struct Options {
    pub mode: Mode,
    pub resize_mode: ResizeMode,
    pub width: u32,
    pub height: u32,
    pub only_shrink: bool,
    pub format: OutputFormat,
    pub quality: u32,
    pub strip_metadata: bool,
    /// "Use original base name (no suffix)" for Resize/Convert,
    /// "Overwrite original files" for rotation.
    pub no_suffix: bool,
    pub suffix: String,
    pub same_output_folder: bool,
    pub output_directory: Option<PathBuf>,
    pub parallel_jobs: usize,
}

impl Options {
    pub fn new(mode: Mode) -> Options {
        Options {
            mode,
            resize_mode: ResizeMode::Width,
            width: 1920,
            height: 1080,
            only_shrink: true,
            format: OutputFormat::Webp,
            quality: 85,
            strip_metadata: false,
            no_suffix: false,
            suffix: mode.default_suffix().to_owned(),
            same_output_folder: true,
            output_directory: None,
            parallel_jobs: 1,
        }
    }

    /// Output extension forced by the operation (Convert only).
    pub fn output_extension(&self) -> Option<&'static str> {
        (self.mode == Mode::Convert).then(|| self.format.key())
    }

    fn custom_output_directory(&self) -> Option<&Path> {
        if self.mode.has_output_folder() && !self.same_output_folder {
            self.output_directory.as_deref().filter(|p| !p.as_os_str().is_empty())
        } else {
            None
        }
    }

    /// The output path requested for an input (before symlink resolution).
    pub fn output_path(&self, input: &Path) -> PathBuf {
        let (base, suffix) = input.file_name().map(fsutil::split_file_name).unwrap_or_default();
        let extension = self.output_extension().map(OsString::from).unwrap_or(suffix);
        let name_suffix = if self.no_suffix { "" } else { self.suffix.as_str() };

        let directory = self
            .custom_output_directory()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| input.parent().map(Path::to_path_buf).unwrap_or_default());

        let mut file_name = fsutil::concat_os(&[&base, OsStr::new(name_suffix)]);
        if !extension.is_empty() {
            file_name.push(".");
            file_name.push(&extension);
        }
        directory.join(file_name)
    }

    /// ImageMagick command-line arguments for one input/output pair.
    pub fn build_arguments(&self, input: &Path, output: &Path) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();

        if self.mode == Mode::Convert && self.format.single_frame() {
            // Reading frame 0 only prevents name-0/name-1 side outputs.
            args.push(fsutil::concat_os(&[input.as_os_str(), OsStr::new("[0]")]));
        } else {
            args.push(input.as_os_str().to_owned());
        }

        let push = |args: &mut Vec<OsString>, items: &[&str]| args.extend(items.iter().map(OsString::from));

        match self.mode {
            Mode::Resize => {
                let mut geometry = match self.resize_mode {
                    ResizeMode::Width => format!("{}x", self.width),
                    ResizeMode::Height => format!("x{}", self.height),
                    ResizeMode::Fit => format!("{}x{}", self.width, self.height),
                };
                if self.only_shrink {
                    geometry.push('>');
                }
                push(&mut args, &["-auto-orient", "-resize", &geometry]);
            }
            Mode::RotateLeft => push(&mut args, &["-auto-orient", "-rotate", "-90"]),
            Mode::RotateRight => push(&mut args, &["-auto-orient", "-rotate", "90"]),
            Mode::Convert => {
                // Apply EXIF Orientation before metadata can be stripped.
                push(&mut args, &["-auto-orient"]);
                // JPEG has no alpha channel: flatten onto white, not black.
                if self.format == OutputFormat::Jpeg {
                    push(&mut args, &["-background", "white", "-alpha", "remove", "-alpha", "off"]);
                }
                if self.strip_metadata {
                    push(&mut args, &["-strip"]);
                }
                if self.format.uses_quality() {
                    push(&mut args, &["-quality", &self.quality.to_string()]);
                }
                if self.format == OutputFormat::Webp {
                    let level = if self.parallel_jobs > 1 { 0 } else { 1 };
                    push(&mut args, &["-define", &format!("webp:thread-level={level}")]);
                }
            }
        }
        args.push(output.as_os_str().to_owned());
        args
    }
}

/// The directory entry that is atomically replaced: symbolic links to an
/// existing file are resolved so the link itself is preserved.
pub fn resolved_commit_path(requested: &Path) -> PathBuf {
    if fsutil::is_symlink(requested) {
        if let Ok(canonical) = std::fs::canonicalize(requested) {
            return canonical;
        }
    }
    fsutil::absolute_path(requested)
}

/// Hidden staging file next to the final destination.
pub fn temporary_output_path(commit_output: &Path, requested_output: &Path, input: &Path) -> PathBuf {
    let mut extension = fsutil::suffix_of(requested_output);
    if extension.is_empty() {
        if let Some(sniffed) = fsutil::sniff_image_extension(input) {
            extension = OsString::from(sniffed);
        }
    }
    let mut name = OsString::from(format!(".thunar-image-converter-{}-{}", std::process::id(), fsutil::random_uuid()));
    if !extension.is_empty() {
        name.push(".");
        name.push(&extension);
    }
    commit_output.parent().unwrap_or(Path::new("/")).join(name)
}

/// ImageMagick coder name for a path (by extension, then by content).
pub fn imagemagick_format_for_path(path: &Path) -> String {
    let mut suffix = fsutil::suffix_of(path).to_string_lossy().to_lowercase();
    if suffix.is_empty() {
        suffix = fsutil::sniff_image_extension(path).unwrap_or("").to_owned();
    }
    match suffix.as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" | "jif" => "JPEG".to_owned(),
        "tif" | "tiff" => "TIFF".to_owned(),
        "heic" | "heif" => "HEIC".to_owned(),
        other => other.to_uppercase(),
    }
}

/// Output formats ImageMagick must be able to write for this batch.
pub fn required_writable_formats(options: &Options, files: &[PathBuf]) -> Vec<String> {
    let mut formats: Vec<String> = if options.mode == Mode::Convert {
        vec![options.format.key().to_uppercase()]
    } else {
        files.iter().map(|f| imagemagick_format_for_path(f)).filter(|f| !f.is_empty()).collect()
    };
    formats.sort_by_key(|f| f.to_lowercase());
    formats.dedup();
    formats
}

/// Everything the dialog must refuse or confirm before a batch starts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct OutputAnalysis {
    pub dangling_symlinks: Vec<PathBuf>,
    pub duplicate_names: Vec<String>,
    pub conflicting_sources: Vec<String>,
    pub hard_linked: Vec<PathBuf>,
    pub source_overwrites: usize,
    pub existing_outputs: usize,
}

pub fn analyze_outputs(options: &Options, files: &[PathBuf]) -> OutputAnalysis {
    let mut analysis = OutputAnalysis::default();
    let mut planned: HashSet<PathBuf> = HashSet::new();
    let mut seen_hard_linked: HashSet<PathBuf> = HashSet::new();
    let selected: HashSet<PathBuf> = files.iter().map(|f| fsutil::identity_path(&fsutil::absolute_path(f))).collect();

    for input in files {
        let target = fsutil::absolute_path(&options.output_path(input));
        let source = fsutil::absolute_path(input);

        if fsutil::is_symlink(&target) && std::fs::canonicalize(&target).is_err() {
            analysis.dangling_symlinks.push(target);
            continue;
        }

        let commit_target = resolved_commit_path(&target);
        let target_identity = fsutil::identity_path(&commit_target);
        let source_identity = fsutil::identity_path(&source);

        if !planned.insert(target_identity.clone()) {
            analysis.duplicate_names.push(fsutil::file_name_lossy(&target));
        }

        let commit_exists = commit_target.exists();
        if commit_exists
            && fsutil::hard_link_count(&commit_target) > 1
            && seen_hard_linked.insert(target_identity.clone())
        {
            analysis.hard_linked.push(target.clone());
        }

        if target_identity == source_identity {
            analysis.source_overwrites += 1;
        } else if selected.contains(&target_identity) {
            analysis.conflicting_sources.push(fsutil::file_name_lossy(&target));
        } else if commit_exists {
            analysis.existing_outputs += 1;
        }
    }

    analysis.dangling_symlinks = fsutil::dedup_preserving_order(&analysis.dangling_symlinks);
    analysis.duplicate_names = fsutil::dedup_preserving_order(&analysis.duplicate_names);
    analysis.conflicting_sources = fsutil::dedup_preserving_order(&analysis.conflicting_sources);
    analysis.hard_linked = fsutil::dedup_preserving_order(&analysis.hard_linked);
    analysis
}

#[derive(Clone, Debug)]
pub struct Fallback {
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    pub warning: String,
}

/// One unit of work for the batch runner.
#[derive(Clone, Debug)]
pub struct Job {
    pub input: PathBuf,
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    pub fallback: Option<Fallback>,
    pub success_warning: Option<String>,
    /// `Some(clockwise)` for a metadata-only JPEG orientation update.
    pub metadata_rotation: Option<bool>,
    pub temporary_output: PathBuf,
    pub final_output: PathBuf,
}

/// Builds the job list. JPEG rotation chooses the safest lossless path:
/// metadata-only for EXIF/XMP-oriented files, `jpegtran -perfect` for
/// normal orientation, ImageMagick as fallback.
pub fn build_jobs(options: &Options, files: &[PathBuf], magick: &Path, jpegtran: Option<&Path>) -> Vec<Job> {
    files
        .iter()
        .map(|input| {
            let requested = fsutil::absolute_path(&options.output_path(input));
            let final_output = resolved_commit_path(&requested);
            let temporary_output = temporary_output_path(&final_output, &requested, input);
            let magick_arguments = options.build_arguments(input, &temporary_output);

            let mut job = Job {
                input: input.clone(),
                program: magick.to_path_buf(),
                arguments: magick_arguments.clone(),
                fallback: None,
                success_warning: None,
                metadata_rotation: None,
                temporary_output: temporary_output.clone(),
                final_output,
            };

            if options.mode.is_rotation() && fsutil::is_jpeg_content(input) {
                plan_jpeg_rotation(&mut job, options.mode, magick, jpegtran, magick_arguments);
            }
            job
        })
        .collect()
}

fn plan_jpeg_rotation(
    job: &mut Job,
    mode: Mode,
    magick: &Path,
    jpegtran: Option<&Path>,
    magick_arguments: Vec<OsString>,
) {
    let info = jpeg::inspect_file(&job.input);
    let effective_exif = if info.exif == 0 { 1 } else { info.exif };

    if info.exif < 0 || info.xmp < 0 {
        job.success_warning = Some(
            tr("JPEG Orientation metadata is malformed or unsupported; lossless rotation was skipped and the image was re-encoded with ImageMagick.")
                .to_owned(),
        );
    } else if info.xmp != 0 && info.xmp != effective_exif {
        job.success_warning = Some(
            tr("JPEG EXIF and XMP Orientation metadata disagree; lossless rotation was skipped and the image was re-encoded with ImageMagick.")
                .to_owned(),
        );
    } else if let (1, Some(jpegtran)) = (effective_exif, jpegtran) {
        // Normal orientation (including EXIF=1 + XMP=1 from Photoshop or
        // Lightroom) is safe for a perfect DCT-domain transform.
        let angle = if mode == Mode::RotateLeft { "270" } else { "90" };
        job.program = jpegtran.to_path_buf();
        job.arguments = vec![
            "-copy".into(),
            "all".into(),
            "-perfect".into(),
            "-rotate".into(),
            angle.into(),
            "-outfile".into(),
            job.temporary_output.as_os_str().to_owned(),
            job.input.as_os_str().to_owned(),
        ];
        job.fallback = Some(Fallback {
            program: magick.to_path_buf(),
            arguments: magick_arguments,
            warning: tr("Lossless JPEG rotation was not possible; the image was re-encoded with ImageMagick.")
                .to_owned(),
        });
    } else if (2..=8).contains(&effective_exif) && (info.xmp == 0 || info.xmp == effective_exif) {
        // Compose the turn into EXIF (and the single matching XMP value).
        job.metadata_rotation = Some(mode == Mode::RotateRight);
        job.fallback = Some(Fallback {
            program: magick.to_path_buf(),
            arguments: magick_arguments,
            warning: tr(
                "Lossless JPEG orientation update was not possible; the image was re-encoded with ImageMagick.",
            )
            .to_owned(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[OsString]) -> Vec<String> {
        args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn output_names() {
        let mut o = Options::new(Mode::Resize);
        assert_eq!(o.output_path(Path::new("/p/a.b.JPG")), PathBuf::from("/p/a.b_resized.JPG"));
        o.no_suffix = true;
        assert_eq!(o.output_path(Path::new("/p/a.jpg")), PathBuf::from("/p/a.jpg"));
        o.same_output_folder = false;
        o.output_directory = Some(PathBuf::from("/out"));
        assert_eq!(o.output_path(Path::new("/p/a.jpg")), PathBuf::from("/out/a.jpg"));

        let mut c = Options::new(Mode::Convert);
        c.format = OutputFormat::Jpeg;
        assert_eq!(c.output_path(Path::new("/p/noext")), PathBuf::from("/p/noext_converted.jpg"));

        let mut r = Options::new(Mode::RotateLeft);
        r.same_output_folder = false;
        r.output_directory = Some(PathBuf::from("/ignored"));
        assert_eq!(r.output_path(Path::new("/p/noext")), PathBuf::from("/p/noext_rotated"));
    }

    #[test]
    fn resize_arguments() {
        let mut o = Options::new(Mode::Resize);
        o.width = 800;
        assert_eq!(
            os(&o.build_arguments(Path::new("/i.png"), Path::new("/o.png"))),
            ["/i.png", "-auto-orient", "-resize", "800x>", "/o.png"]
        );
        o.resize_mode = ResizeMode::Fit;
        o.height = 600;
        o.only_shrink = false;
        assert_eq!(os(&o.build_arguments(Path::new("/i"), Path::new("/o")))[3], "800x600");
        o.resize_mode = ResizeMode::Height;
        assert_eq!(os(&o.build_arguments(Path::new("/i"), Path::new("/o")))[3], "x600");
    }

    #[test]
    fn convert_arguments() {
        let mut o = Options::new(Mode::Convert);
        o.format = OutputFormat::Jpeg;
        o.strip_metadata = true;
        o.quality = 90;
        assert_eq!(
            os(&o.build_arguments(Path::new("/i.gif"), Path::new("/o.jpg"))),
            [
                "/i.gif[0]",
                "-auto-orient",
                "-background",
                "white",
                "-alpha",
                "remove",
                "-alpha",
                "off",
                "-strip",
                "-quality",
                "90",
                "/o.jpg"
            ]
        );
        o.format = OutputFormat::Webp;
        o.strip_metadata = false;
        o.parallel_jobs = 4;
        assert_eq!(
            os(&o.build_arguments(Path::new("/i.gif"), Path::new("/o.webp"))),
            ["/i.gif", "-auto-orient", "-quality", "90", "-define", "webp:thread-level=0", "/o.webp"]
        );
        o.format = OutputFormat::Png;
        assert_eq!(os(&o.build_arguments(Path::new("/i"), Path::new("/o.png"))), ["/i[0]", "-auto-orient", "/o.png"]);
    }

    #[test]
    fn rotate_arguments() {
        let o = Options::new(Mode::RotateLeft);
        assert_eq!(os(&o.build_arguments(Path::new("/i"), Path::new("/o")))[1..4], ["-auto-orient", "-rotate", "-90"]);
    }

    #[test]
    fn format_names() {
        assert_eq!(imagemagick_format_for_path(Path::new("/x/a.JFIF")), "JPEG");
        assert_eq!(imagemagick_format_for_path(Path::new("/x/a.tif")), "TIFF");
        assert_eq!(imagemagick_format_for_path(Path::new("/x/a.heif")), "HEIC");
        assert_eq!(imagemagick_format_for_path(Path::new("/x/a.webp")), "WEBP");
        let o = Options::new(Mode::RotateRight);
        let files = [PathBuf::from("/a.png"), PathBuf::from("/b.PNG"), PathBuf::from("/c.jpeg")];
        assert_eq!(required_writable_formats(&o, &files), ["JPEG", "PNG"]);
    }

    #[test]
    fn temporary_name_shape() {
        let t = temporary_output_path(Path::new("/d/out.webp"), Path::new("/d/out.webp"), Path::new("/x"));
        let name = t.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with(&format!(".thunar-image-converter-{}-", std::process::id())));
        assert!(name.ends_with(".webp"));
        assert_eq!(t.parent(), Some(Path::new("/d")));
    }
}
