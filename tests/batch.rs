// SPDX-License-Identifier: GPL-3.0-or-later
//! End-to-end batch tests against the real `magick` / `jpegtran` binaries.
//! Tests are skipped (with a note) when ImageMagick is not installed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use thunar_image_converter::plan::{self, Mode, Options, OutputFormat, ResizeMode};
use thunar_image_converter::runner::Batch;
use thunar_image_converter::{fsutil, jpeg, magick, scan};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("tic-e2e-{name}-{}", fsutil::random_uuid()));
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn magick_or_skip() -> Option<PathBuf> {
    let found = magick::executable();
    if found.is_none() {
        eprintln!("skipping: 'magick' not found in PATH");
    }
    found
}

fn make_image(magick: &Path, spec: &[&str], output: &Path) {
    let status = Command::new(magick).args(spec).arg(output).status().unwrap();
    assert!(status.success(), "could not create {}", output.display());
}

fn identify(magick: &Path, path: &Path) -> String {
    let out = Command::new(magick).arg(path).args(["-format", "%m %wx%h", "info:"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn run(options: &Options, files: &[PathBuf], magick: &Path) -> thunar_image_converter::runner::Summary {
    let jpegtran = if options.mode.is_rotation() { magick::jpegtran() } else { None };
    let jobs = plan::build_jobs(options, files, magick, jpegtran.as_deref());
    Batch::run_blocking(jobs, options.parallel_jobs)
}

#[test]
fn resize_by_width_in_parallel() {
    let Some(magick) = magick_or_skip() else { return };
    let dir = Scratch::new("resize");
    let files: Vec<PathBuf> = (0..5)
        .map(|i| {
            let p = dir.path(&format!("img{i}.png"));
            make_image(&magick, &["-size", "800x600", "xc:green"], &p);
            p
        })
        .collect();

    let mut options = Options::new(Mode::Resize);
    options.resize_mode = ResizeMode::Width;
    options.width = 400;
    options.parallel_jobs = 3;
    let summary = run(&options, &files, &magick);
    assert_eq!((summary.succeeded, summary.failed), (5, 0), "{summary:?}");
    assert_eq!(identify(&magick, &dir.path("img0_resized.png")), "PNG 400x300");
    assert!(dir.names().iter().all(|n| !n.starts_with('.')), "no staging files left: {:?}", dir.names());

    // Fit + do not enlarge
    options.resize_mode = ResizeMode::Fit;
    options.width = 2000;
    options.height = 100;
    options.no_suffix = true;
    let summary = run(&options, &files[..1], &magick);
    assert_eq!(summary.succeeded, 1);
    assert_eq!(identify(&magick, &files[0]), "PNG 133x100");
}

#[test]
fn convert_png_with_alpha_to_jpeg_and_webp() {
    let Some(magick) = magick_or_skip() else { return };
    let dir = Scratch::new("convert");
    let input = dir.path("alpha.png");
    make_image(&magick, &["-size", "64x64", "xc:none", "-fill", "red", "-draw", "rectangle 0,0 31,63"], &input);

    let mut options = Options::new(Mode::Convert);
    options.format = OutputFormat::Jpeg;
    options.quality = 90;
    let summary = run(&options, std::slice::from_ref(&input), &magick);
    assert_eq!(summary.succeeded, 1, "{summary:?}");
    let output = dir.path("alpha_converted.jpg");
    assert_eq!(identify(&magick, &output), "JPEG 64x64");
    // The transparent half must be flattened onto white, not black.
    let pixel = Command::new(&magick).arg(&output).args(["-format", "%[pixel:p{60,32}]", "info:"]).output().unwrap();
    let pixel = String::from_utf8_lossy(&pixel.stdout).to_lowercase();
    assert!(pixel.contains("white") || pixel.contains("255,255,255") || pixel.contains("(25"), "pixel = {pixel}");

    if magick::can_write_format("webp") {
        options.format = OutputFormat::Webp;
        let summary = run(&options, &[input], &magick);
        assert_eq!(summary.succeeded, 1, "{summary:?}");
        assert!(identify(&magick, &dir.path("alpha_converted.webp")).starts_with("WEBP"));
    }
}

#[test]
fn jpeg_rotation_paths() {
    let Some(magick) = magick_or_skip() else { return };
    let dir = Scratch::new("rotate");

    // EXIF Orientation 6 → metadata-only update; pixels must stay identical.
    let oriented = dir.path("oriented.jpg");
    make_image(&magick, &["-size", "320x240", "gradient:red-blue"], &oriented);
    fs::write(&oriented, with_exif_orientation(&fs::read(&oriented).unwrap(), 6)).unwrap();
    assert_eq!(jpeg::inspect_file(&oriented).exif, 6);
    let before_scan = scan_data(&fs::read(&oriented).unwrap());

    // Normal orientation, perfect-transform-friendly size → jpegtran (if any).
    let normal = dir.path("normal.jpg");
    make_image(&magick, &["-size", "640x480", "gradient:green-yellow"], &normal);

    // Odd size → jpegtran -perfect fails → ImageMagick fallback with warning.
    let odd = dir.path("odd.jpg");
    make_image(&magick, &["-size", "321x241", "plasma:"], &odd);

    let options = Options::new(Mode::RotateRight);
    let files = vec![oriented.clone(), normal.clone(), odd.clone()];
    let summary = run(&options, &files, &magick);
    assert_eq!((summary.succeeded, summary.failed), (3, 0), "{summary:?}");

    let rotated = dir.path("oriented_rotated.jpg");
    assert_eq!(jpeg::inspect_file(&rotated).exif, 3, "6 rotated clockwise is 3");
    assert_eq!(scan_data(&fs::read(&rotated).unwrap()), before_scan, "metadata-only: scan data untouched");

    assert_eq!(identify(&magick, &dir.path("normal_rotated.jpg")), "JPEG 480x640");
    assert_eq!(identify(&magick, &dir.path("odd_rotated.jpg")), "JPEG 241x321");

    if magick::jpegtran().is_some() {
        assert_eq!(summary.warnings.len(), 1, "{:?}", summary.warnings);
        assert!(summary.warnings[0].starts_with("odd.jpg: "));
    }
}

#[test]
fn overwrite_keeps_permissions_and_symlink() {
    let Some(magick) = magick_or_skip() else { return };
    let dir = Scratch::new("overwrite");
    let target = dir.path("real.png");
    make_image(&magick, &["-size", "100x50", "xc:blue"], &target);
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let link = dir.path("link.png");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let mut options = Options::new(Mode::RotateLeft);
    options.no_suffix = true;
    let analysis = plan::analyze_outputs(&options, std::slice::from_ref(&link));
    assert_eq!(analysis.source_overwrites, 1);

    let summary = run(&options, std::slice::from_ref(&link), &magick);
    assert_eq!(summary.succeeded, 1, "{summary:?}");
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link itself is preserved");
    assert_eq!(identify(&magick, &target), "PNG 50x100");
    assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o640);
}

#[test]
fn conflicts_are_detected_before_processing() {
    let Some(magick) = magick_or_skip() else { return };
    let dir = Scratch::new("conflicts");
    let a = dir.path("a.png");
    let a_jpg = dir.path("a.jpg");
    make_image(&magick, &["-size", "8x8", "xc:red"], &a);
    make_image(&magick, &["-size", "8x8", "xc:red"], &a_jpg);

    let mut options = Options::new(Mode::Convert);
    options.format = OutputFormat::Webp;
    options.no_suffix = true;
    let analysis = plan::analyze_outputs(&options, &[a.clone(), a_jpg.clone()]);
    assert_eq!(analysis.duplicate_names, ["a.webp"]);

    options.format = OutputFormat::Jpeg;
    let analysis = plan::analyze_outputs(&options, &[a, a_jpg]);
    assert_eq!(analysis.conflicting_sources, ["a.jpg"]);
    assert_eq!(analysis.source_overwrites, 1);

    let dangling = dir.path("x_converted.jpg");
    std::os::unix::fs::symlink(dir.path("missing.jpg"), &dangling).unwrap();
    let x = dir.path("x.png");
    make_image(&magick, &["-size", "8x8", "xc:red"], &x);
    let mut options = Options::new(Mode::Convert);
    options.format = OutputFormat::Jpeg;
    let analysis = plan::analyze_outputs(&options, &[x]);
    assert_eq!(analysis.dangling_symlinks.len(), 1);
}

/// Bytes from the first Start-of-Scan marker to the end of the file.
fn scan_data(data: &[u8]) -> Vec<u8> {
    let position = data.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    data[position..].to_vec()
}

/// Inserts a minimal little-endian EXIF APP1 segment with one Orientation
/// entry directly after SOI.
fn with_exif_orientation(jpeg_data: &[u8], orientation: u16) -> Vec<u8> {
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II");
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&0x0112u16.to_le_bytes());
    tiff.extend_from_slice(&3u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&orientation.to_le_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_le_bytes());
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff);

    let mut out = jpeg_data[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(&jpeg_data[2..]);
    out
}

#[test]
fn convert_folder_tree_into_output_folder_keeping_structure() {
    let Some(magick) = magick_or_skip() else { return };
    let dir = Scratch::new("folder");
    let products = dir.path("products");
    fs::create_dir_all(products.join("shoes/red")).unwrap();
    make_image(&magick, &["-size", "64x48", "xc:blue"], &products.join("a.png"));
    make_image(&magick, &["-size", "64x48", "xc:red"], &products.join("shoes/b.jpg"));
    make_image(&magick, &["-size", "64x48", "xc:red"], &products.join("shoes/red/c.gif"));
    fs::write(products.join("shoes/readme.txt"), b"not an image").unwrap();
    let output = dir.path("out");
    fs::create_dir_all(&output).unwrap();

    let found = scan::collect_images(std::slice::from_ref(&products), true, &[]);
    assert_eq!(found.files.len(), 3, "{found:?}");

    let mut options = Options::new(Mode::Convert);
    options.format = OutputFormat::Webp;
    options.no_suffix = true;
    options.same_output_folder = false;
    options.output_directory = Some(output.clone());
    options.source_roots = vec![products.clone()];
    options.parallel_jobs = 2;
    for file in &found.files {
        fs::create_dir_all(options.output_path(file).parent().unwrap()).unwrap();
    }
    let summary = run(&options, &found.files, &magick);
    assert_eq!((summary.succeeded, summary.failed), (3, 0), "{summary:?}");
    assert_eq!(identify(&magick, &output.join("a.webp")), "WEBP 64x48");
    assert_eq!(identify(&magick, &output.join("shoes/b.webp")), "WEBP 64x48");
    assert_eq!(identify(&magick, &output.join("shoes/red/c.webp")), "WEBP 64x48");
}

#[test]
fn large_jpeg_resize_uses_decode_hint_with_identical_dimensions() {
    let Some(magick) = magick_or_skip() else { return };
    let dir = Scratch::new("hint");
    let input = dir.path("big.jpg");
    make_image(&magick, &["-size", "2400x1600", "gradient:red-blue", "-quality", "90"], &input);

    let mut options = Options::new(Mode::Resize);
    options.width = 500;
    let jobs = plan::build_jobs(&options, std::slice::from_ref(&input), &magick, None);
    assert!(jobs[0].jpeg_resize.unwrap().decode_arguments(&input).is_some(), "2400 px to 500 px allows 1/2 scale");
    let summary = Batch::run_blocking(jobs, 1);
    assert_eq!(summary.succeeded, 1, "{summary:?}");
    assert_eq!(identify(&magick, &dir.path("big_resized.jpg")), "JPEG 500x333");
}
