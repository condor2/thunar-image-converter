# Thunar Image Converter 0.6.0

Batch image tools for Xfce Thunar, written in Rust with a GTK 4 interface, powered by ImageMagick and optional `jpegtran` lossless JPEG transforms.

Right-click images — or a whole folder of them — and resize, rotate or convert them in parallel.

<p align="center">
  <img src="docs/folder-context-menu.png" alt="Thunar context menu with Image Tools: Resize Images in Folder and Convert Images in Folder" width="440">
  <img src="docs/convert-dialog.png" alt="Convert Images dialog for a folder, with the Include subfolders option" width="330">
</p>

## What's new in 0.6.0

- **Folder processing.** Right-click a folder (or the empty background of an open folder) and choose *Resize Images in Folder...* or *Convert Images in Folder...*. No need to select tens of thousands of files by hand — which could also exceed the kernel's command-line size limit.
- **Include subfolders**, with the subfolder structure recreated below a separate output folder.
- **Faster JPEG resizing.** Large JPEGs are decoded directly at 1/2, 1/4 or 1/8 scale when the target size allows it — about 2.5× faster on 50 MP photos, with visually identical output.
- **All CPU cores by default.** The default number of parallel jobs is now the number of logical processors (it was capped at 4).
- **Large batches.** Preparing a batch of 30,000 files takes about one second; previously several steps grew quadratically with the number of files.
- **French translation** (thanks to lafricain79) and **Debian/Ubuntu build instructions**.
- **Translations are now gettext `.po` files** in `po/`. A new language is a single file and needs no code change; see [Translations](#translations).
- `uninstall.sh` now works when a pre-0.5 (C++/Qt) binary is still installed.

Version 0.5.0 was a complete rewrite of the former C++/Qt 6 application; the Python `uca.xml` helper is gone because Custom Actions management is built into the executable.

## Features

- Resize by width, by height, or inside a width × height box while preserving aspect ratio.
- Optional "do not enlarge smaller images" behaviour.
- Rotate 90° left or right, using EXIF/XMP metadata-only rotation for oriented JPEGs and lossless `jpegtran` transforms for compatible normal-orientation JPEGs.
- Convert to WebP, AVIF, JPEG, or PNG.
- Process whole folders, optionally including subfolders, from the folder's context menu.
- Select a separate output folder for Resize or Convert; images from selected folders keep their subfolder structure there.
- Optional metadata removal.
- JPEG conversion flattens transparency onto white instead of black.
- Conversion applies EXIF Orientation before metadata can be removed.
- Animated GIF / multi-page TIFF to JPEG, PNG or AVIF uses the first frame/page only.
- Remembers commonly used Resize, Convert, output-folder, suffix, and parallel-job settings between invocations.
- Batch processing with configurable parallel workers (default: one per logical CPU); ImageMagick internal threading is limited when several workers are active.
- Fast JPEG downscaling through libjpeg DCT scaling (`jpeg:size` decode hint), computed per file from the real dimensions and EXIF orientation.
- Atomic output staging: processing writes to a hidden temporary file in the destination directory and the final path is replaced only after a successful result.
- Cancel stops new work, keeps the progress window modal while running jobs terminate (SIGTERM, then SIGKILL after 1.5 s, sent to each job's whole process group), and never commits a partially written file.
- Existing symlink targets are resolved for the atomic commit; dangling output symlinks are refused.
- Best-effort preservation of permissions and Linux user/ACL extended attributes when replacing an existing file.
- English, Romanian and French interface and context-menu strings. Translations are standard gettext `.po` files, embedded in the binary at build time.
- Stale temporary files created by the application are cleaned conservatively.

## Thunar integration

Thunar Custom Actions are stored in:

```text
~/.config/Thunar/uca.xml
```

The executable manages its own actions:

```bash
thunar-image-converter --uca check     # validate uca.xml without modifying it
thunar-image-converter --uca install   # add or refresh the six actions
thunar-image-converter --uca remove    # remove only this application's actions
```

`--uca-file <path>` selects another file and `--binary <path>` sets the executable written into the actions (default: the running program).

The manager preserves unrelated actions byte-for-byte. It removes only entries carrying the application's own marker, validates the XML before and after modification, creates a timestamped backup only when a change is actually written, keeps only the five newest backups, and writes atomically (temporary file + `fsync` + `rename`).

Old `uca.xml` files created by Thunar 1.8.x are supported even when their XML declaration uses the historic invalid attribute order. The declaration is repaired only when the file actually needs to be modified.

All actions use Thunar's `%F` field code and `<submenu>` grouping:

- Four image actions use `<image-files/>` filtering and an explicit supported-extension pattern list, so they are shown only for JPEG/JFIF, PNG, WebP, AVIF, TIFF, BMP, GIF, HEIC and HEIF files.
- Two folder actions use `<directories/>`. They are shown for selected folders and on the background of an open folder (then `%F` is the current folder).

For selected images:

```text
Image Tools
  Resize Images...
  Rotate Left 90°
  Rotate Right 90°
  Convert Images...
```

For folders:

```text
Image Tools
  Resize Images in Folder...
  Convert Images in Folder...
```

On a Romanian desktop:

```text
Instrumente imagini
  Redimensionează imaginile...
  Rotește la stânga 90°
  Rotește la dreapta 90°
  Convertește imaginile...
  Redimensionează imaginile din folder...
  Convertește imaginile din folder...
```

On a French desktop:

```text
Outils image
  Redimensionner les images...
  Pivoter à gauche de 90°
  Pivoter à droite de 90°
  Convertir les images...
  Redimensionner les images du dossier...
  Convertir les images du dossier...
```

Rotation is intentionally not offered for whole folders.

The Custom Action labels are written into `uca.xml` at install time, in the language selected by `LC_ALL`, then `LC_MESSAGES`, then `LANG`, using the same `po/*.po` translations as the interface. After changing the desktop language, run `thunar-image-converter --uca install` again to regenerate the labels.

## Requirements on Arch Linux

```bash
sudo pacman -S --needed \
  base-devel rust gtk4 \
  imagemagick libjpeg-turbo libwebp libheif \
  thunar
```

Building requires Rust 1.92 or newer and GTK 4.10 or newer (development files are part of the `gtk4` package on Arch Linux). `libjpeg-turbo` provides `jpegtran`, used for normal-orientation JPEGs when a perfect lossless transform is possible.

ImageMagick 7 must provide the `magick` executable. WebP and AVIF/HEIF support depends on the delegates enabled in the installed ImageMagick package. Before a batch starts, the application refuses output formats that ImageMagick reports as non-writable; this also prevents in-place HEIC/HEIF resize or rotation when an encoder is unavailable.

GTK 4 follows the GTK theme configured for Xfce when that theme provides GTK 4 styles; otherwise the default Adwaita look is used. Image processing does not depend on the theme.

## Requirements on Debian and Ubuntu

Install the build tools, GTK 4 development files, rust, Thunar and `jpegtran`:

```sh
sudo apt install build-essential pkg-config libgtk-4-dev \
  libjpeg-turbo-progs thunar rustup
```

- `build-essential` and `pkg-config` provide the C compiler and the GTK discovery used by `install.sh`.
- `libgtk-4-dev` provides GTK 4 and its development dependencies (GTK 4.10 or newer is required; Ubuntu 24.04 ships 4.14).
- `libjpeg-turbo-progs` provides `jpegtran`, used for lossless JPEG transforms. It is optional: without it, normal-orientation JPEGs are re-encoded by ImageMagick.
- `thunar` is required for the context-menu actions.

Optional WebP and HEIF/AVIF support: `sudo apt install webp libwebp7 libheif1`. The formats actually available depend on the delegates enabled in your ImageMagick build.

### Rust 1.92 or newer

Building requires Rust 1.92 or newer. The distribution `rustc`/`cargo` packages are usually too old (Ubuntu 24.04 ships Rust 1.75), so do not install them with `apt`. Install rustup instead and download the stable toolchain:

```sh
rustup default stable
rustc --version    # must report 1.92 or newer
```

Without the `rustup default stable` step, rustup stops with the error "rustup could not choose a version of rustc to run".

If your distribution does not package rustup, use the official installer from https://rustup.rs instead.

### ImageMagick 7 (`magick`)

The application requires the `magick` executable from ImageMagick 7.

- **Ubuntu 24.04 LTS:** the `imagemagick` package is version 6.9, which only provides `convert` and does not work. Install ImageMagick 7 separately, for example by downloading the official AppImage from https://imagemagick.org, renaming it to `magick` and placing it in your `PATH` (for example `/usr/local/bin/magick`; the AppImage needs `libfuse2t64`), or by building ImageMagick 7 from source.

- **Debian 13 and newer, Ubuntu 25.04 and newer:** recent releases ship ImageMagick 7, so `sudo apt install imagemagick` provides `magick`.

In every case, verify before running `./install.sh`:

```sh
magick -version    # must report ImageMagick 7.x
```

## Install

Run as your normal desktop user:

```bash
chmod +x install.sh
./install.sh
```

Do not run `sudo ./install.sh`; the script refuses to run as root and asks for elevated privileges only when copying the executable into `/usr/local/bin`.

The installer checks the toolchain and ImageMagick, builds the release binary with `cargo build --release --locked`, verifies that the existing Thunar `uca.xml` can be handled safely *before* touching `/usr/local/bin`, then installs the binary and merges the six Custom Actions. If that final merge fails, the previous system binary is restored, or the newly installed one is removed if there was no previous version.

Installed executable:

```text
/usr/local/bin/thunar-image-converter
```

Restart Thunar after installation:

```bash
thunar -q
thunar &
```

Then right-click one or more image files, or a folder, and open `Image Tools` / `Instrumente imagini`.

After upgrading from 0.5.x, run `./install.sh` again (or `thunar-image-converter --uca install`) so the two folder actions are added to `uca.xml`.

## Uninstall

Run from the source directory:

```bash
./uninstall.sh
```

The uninstaller uses the installed executable (or the one in `target/release`, building it with Cargo if necessary) to remove only the managed actions. An executable without `--uca` support — the C++/Qt binary of 0.4.x — is never used for that. The actions are identified by the hidden `tic-...` unique ID or the legacy description marker. Unrelated/manual Custom Actions are preserved. If no managed action exists, `uca.xml` is left untouched and no backup is created.

## Folder processing

<p align="center">
  <img src="docs/folder-confirmation.png" alt="Confirmation dialog: Process images in folder? Found 13 images." width="400">
</p>

When folders are selected, the dialog shows a *Source* section with **Include subfolders** (remembered between invocations). The folders are scanned only when *Process* is pressed, and a confirmation shows how many images were found before anything is written.

- Images are recognised by extension (the same list as the image actions, in any letter case).
- Hidden files and folders (names starting with `.`) are skipped; this also excludes the application's own staging files.
- Symbolic links to image files are included; symbolic links to folders are not followed, and every folder is listed at most once, so link loops or bind mounts cannot cause endless scans.
- Folders that cannot be read are skipped and counted in the confirmation.
- With *Same folder as source*, each output is written next to its image, inside its own subfolder.
- With a separate output folder, the subfolder structure below the selected folder is recreated there (missing folders are created after the confirmations): `products/shoes/red/a.jpg` → `output/shoes/red/a.webp`. When several folders are selected, each keeps its own name as the first level (`output/products/...`, `output/archive/...`), so their contents cannot collide.
- The output folder itself is never scanned, even when it lies inside the selected tree.
- Results of an earlier run are not processed again: a scanned file that is the planned output of another image in the same batch (for example `photo_converted.webp` next to `photo.jpg`) is skipped and counted in the confirmation; the new run then replaces it after the usual "existing output files" confirmation. This applies only when a filename suffix is used, because only then is the name certainly one this application produced. With *Use original base name*, a matching file could be an unrelated original (`a.png` → `a.jpg` next to an original `a.jpg`), so the batch is refused as a conflict instead; choose a separate output folder in that case. Individually selected files are never skipped.

All the usual safety checks below apply to the collected images exactly as to a manual selection. Warning dialogs list at most 15 names, followed by "... and N more".

## Safety behaviour

If an output path is the same file as its source, including JPEG → JPEG or PNG → PNG conversion with "Use original base name", the application asks for explicit confirmation before processing.

All image outputs are written to hidden temporary files in the same directory as the final destination. A successful job is followed by an atomic `rename(2)` commit. On failure or cancellation the temporary file is removed instead of committing a partially written image.

If an output path would replace another selected source image, or two selected inputs would generate the same output path, the batch is refused before any worker starts.

Hard-linked output files are detected. Atomic replacement changes only the selected directory entry, so the application warns before continuing when an existing destination has multiple hard links.

Metadata preservation when replacing an existing file is best-effort. Failure to copy permissions, ACLs, or user extended attributes is reported as a warning; a valid processed image is not discarded solely because optional filesystem metadata could not be preserved.

Child processes are registered and signaled under the same lock as the cancel flag, and a child is unregistered before it is reaped, so a cancellation can never signal a recycled process ID.

## Conversion notes

`-auto-orient` is applied during conversion before optional metadata stripping, so phone photos retain their displayed orientation after EXIF Orientation is removed.

When converting transparency to JPEG, transparent pixels are composited onto white.

When "Remove EXIF and other metadata" is enabled, ImageMagick `-strip` also removes embedded ICC color profiles. The dialog states this explicitly so wide-gamut images are not silently assumed to retain their original profile.

JPEG, normal PNG, and AVIF are treated as single-image output formats. When the source contains multiple frames/pages, such as an animated GIF or multi-page TIFF, only frame/page 0 is used for those outputs.

## JPEG lossless rotation

JPEG/JFIF rotation automatically chooses the safest available path:

1. The application parses EXIF Orientation itself and uses the same parser for both the decision and metadata rewrite.
2. XMP `tiff:Orientation` is parsed too: 0 means missing, 1–8 is a valid value, and -1 means present but not safely interpretable.
3. If effective EXIF Orientation is normal (1, including a missing EXIF tag) and XMP is missing or also 1, `jpegtran -copy all -perfect -rotate 90/270` is used when available. Common Photoshop/Lightroom JPEGs with EXIF=1 and XMP=1 therefore stay on the lossless DCT path.
4. If EXIF Orientation is 2–8 and XMP is absent, or contains exactly one matching value, the requested rotation is composed into metadata only. EXIF is updated and, when present, the matching XMP ASCII digit is updated in place. JPEG pixel data is not decoded or recompressed.
5. If EXIF or XMP Orientation is malformed, or the two metadata representations disagree, the job takes the conservative ImageMagick path. If a perfect `jpegtran` transform is not possible, that job also falls back to ImageMagick. Re-encoded JPEGs are reported with a warning.

The metadata-only XMP rewrite accepts both common forms:

```xml
tiff:Orientation="6"
<tiff:Orientation>6</tiff:Orientation>
```

It rewrites XMP only when exactly one semantic orientation value is present and it agrees with EXIF. Multiple/ambiguous values are not partially modified.

JPEG orientation inspection reads the marker/header chain before Start of Scan. File I/O begins with a 256 KiB prefix and reads the remainder only when the complete header chain is not present in that prefix.

If `jpegtran` is missing, EXIF/XMP-oriented JPEGs can still use the metadata-only lossless path. Normal-orientation JPEGs continue through ImageMagick and are re-encoded.

For the `jpegtran` path, `-copy all` preserves embedded EXIF thumbnails as-is, so an embedded thumbnail can still show the pre-rotation orientation. `jpegtran` also does not update EXIF `PixelXDimension` / `PixelYDimension` after a 90° physical transform. These limitations do not apply to metadata-only rotation because the stored pixel matrix is unchanged.

## Performance

### Parallel processing

The default worker count is the number of logical processors; it never exceeds the number of selected files (folder selections allow every core, because their image count is only known after the scan).

When more than one worker is used, each ImageMagick child process receives:

```text
MAGICK_THREAD_LIMIT=1
```

A conservative per-worker `MAGICK_MEMORY_LIMIT` is also calculated from physical memory when available. This avoids multiplying ImageMagick's own OpenMP parallelism by the number of child processes.

The remembered worker preference is not overwritten when a small current selection temporarily clamps the spin box to fewer jobs.

### Fast JPEG resizing

For Resize, each worker reads the JPEG header (frame size and EXIF/XMP orientation) right before the file is processed and, when the target is small enough, passes ImageMagick a `-define jpeg:size=WxH` hint. libjpeg then decodes the image directly at 1/2, 1/4 or 1/8 scale using DCT scaling instead of decoding every pixel first.

- The reduction is chosen so the decoded image is always at least twice the final size in both directions; the normal ImageMagick resize then produces a visually identical result (PSNR ≈ 46 dB against a full decode in tests).
- Orientation is taken into account (orientation 5–8 swaps width and height). When EXIF and XMP disagree or cannot be read, the hint must be valid for both orientations.
- No hint is passed when no reduction is possible, because ImageMagick would otherwise *enlarge* small images during decoding. Lossless, hierarchical and arithmetic-coded JPEGs are left alone.
- The ImageMagick fallback of a job never receives the hint.

Measured on an 8000×6000 JPEG resized to 1920 px wide: 1.72 s → 0.64 s.

### Large batches

Every step between pressing *Process* and the first worker scales linearly with the number of files, and the file-system work runs outside the GTK main loop so the window stays responsive. For 30,000 images in 30 folders: scan ≈ 0.02 s, previous-output detection ≈ 0.3 s, safety analysis ≈ 0.6 s, job creation ≈ 0.3 s. Path identities are resolved once per directory instead of once per path component, and staging-file cleanup lists each destination directory once.

## Persistent settings

Settings are stored in the same INI file used by the 0.4.x Qt releases, so existing preferences carry over after upgrading:

```text
~/.config/ThunarImageConverter/thunar-image-converter.conf
```

They include Resize mode and dimensions, Convert format and quality, suffix choices, custom output folders, metadata removal, *Include subfolders* and the preferred parallel-job count. If a saved custom folder no longer exists, the next invocation falls back to the source folder.

Canceling or closing the options dialog does not save modified settings; only a batch that passed validation and confirmations is remembered. The file contains no personal or company identifiers.

## Translations

The interface follows the usual Unix preference order: each entry of `LANGUAGE`, then `LC_ALL`, `LC_MESSAGES` or `LANG`. A locale such as `fr_BE.UTF-8` uses `po/fr_BE.po` when it exists, otherwise `po/fr.po`. The first preferred language that is English (or `C`/`POSIX`) or has a translation wins; anything untranslated falls back to English. Standard GTK dialogs (such as the folder chooser) use GTK's own installed translations.

Available translations:

| Language | File | Translator |
|---|---|---|
| Romanian | `po/ro.po` | condor2 |
| French | `po/fr.po` | lafricain79 |

Translations are standard gettext `.po` files. `build.rs` embeds every `po/*.po` file into the binary, so nothing is installed next to the executable and adding a language needs no code change. Only the selected language is parsed at startup.

### Adding a language

1. Copy the template, using the language code (`de`, `es`, `pt_BR`, `sr@latin`, ...) as the file name:

   ```bash
   cp po/thunar-image-converter.pot po/de.po
   ```

2. Translate it with Poedit, Lokalize, GNOME Translation Editor, or any text editor. In the header, set `Language:` to the code, and set `Plural-Forms:` to the rule of your language (see the [gettext plural forms list](https://www.gnu.org/software/gettext/manual/html_node/Plural-forms.html)), for example `nplurals=2; plural=(n != 1);`.
3. Keep the placeholders. `%1`, `%2`, ... are replaced with names or numbers, `%n` with the count in plural messages, and `\n` is a line break. Entries marked `#, qt-format` contain such placeholders.
4. Check and test the translation:

   ```bash
   msgfmt --check --statistics -o /dev/null po/de.po
   cargo test
   LANG=de_DE.UTF-8 cargo run -- --resize some-image.jpg
   ```

5. Open a pull request containing only the new `.po` file. Untranslated entries (`msgstr ""`) are allowed and shown in English.

Menu labels marked "Thunar context menu" are written into `uca.xml` when the actions are installed. Run `thunar-image-converter --uca install` again to see your translation in Thunar.

### Updating a translation

When the sources change, the maintainer regenerates the template with `UPDATE_POT=1 cargo test --lib template_is_up_to_date`. Merge the new and changed texts into a translation with:

```bash
msgmerge --update --backup=none po/de.po po/thunar-image-converter.pot
```

Poedit's *Translation → Update from POT file* does the same.

### Checks

`cargo test` checks every `.po` file in `po/`:

- it must parse;
- it must be UTF-8 and declare its language;
- its plural rule must work for every count;
- plural messages must have all their forms;
- translations must keep the `%1`, `%2`, ... placeholders of the English text.

It also verifies that the template matches the sources. Romanian is maintained together with the code and must stay complete. Other languages may be partial.

## Manual build and tests

```bash
cargo build --release
cargo test
```

The end-to-end tests in `tests/batch.rs` run real ImageMagick and `jpegtran` batches and are skipped when `magick` is not installed.

Examples:

```bash
./target/release/thunar-image-converter --resize image1.jpg image2.png
./target/release/thunar-image-converter --rotate-right photo.jpg
./target/release/thunar-image-converter --convert file:///home/user/Pictures/image1.jpg
./target/release/thunar-image-converter --convert ~/Pictures/products
```

To try the interface in another language, set `LANG`, for example `LANG=fr_FR.UTF-8 ./target/release/thunar-image-converter --resize image1.jpg`.

Exit status: 0 when a batch finished and the dialog closed, 1 when the dialog was canceled, 2 for an invalid invocation (no operation, or no valid files or folders).

## Source layout

```text
src/main.rs      entry point and command dispatch
src/cli.rs       command-line parsing, file:// URLs, files vs. folders
src/scan.rs      collecting the images inside selected folders
src/plan.rs      output naming, ImageMagick arguments, JPEG decode hint, conflict analysis, job planning
src/runner.rs    parallel workers, fallback, atomic commit, cancellation
src/jpeg.rs      EXIF/XMP Orientation parser and metadata-only rotation
src/magick.rs    ImageMagick discovery, coder probing, stale staging cleanup
src/uca.rs       Thunar uca.xml manager
src/settings.rs  QSettings-compatible INI storage
src/i18n.rs      translation lookup and language selection (tr, trn, fill)
src/i18n/po.rs   gettext .po reader and plural-form expressions
build.rs         embeds every po/*.po file into the binary
po/              translation template (.pot) and translations (.po)
src/ui/          GTK 4 dialog, progress window and message boxes
tests/batch.rs   end-to-end tests with real ImageMagick / jpegtran
docs/            README screenshots
```

See [AGENTS.md](AGENTS.md) for contributor and coding-agent guidelines.

## Current limitations

- The application is intentionally exposed through Thunar Custom Actions and is not installed as a standalone desktop launcher.

## License

Thunar Image Converter is licensed under the GNU General Public License v3.0 or later.

See [LICENSE](LICENSE) for the full license text.
