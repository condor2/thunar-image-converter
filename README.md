# Thunar Image Converter 0.4.6

Batch image tools for Xfce Thunar, powered by Qt 6, ImageMagick and optional `jpegtran` lossless JPEG transforms.

This release keeps the Thunar edition at feature parity with Dolphin Image Converter 0.4.5 while preserving the native Thunar Custom Actions integration and its safe `uca.xml` installer.

## Features

- Resize by width, by height, or inside a width × height box while preserving aspect ratio.
- Optional "do not enlarge smaller images" behavior.
- Rotate 90° left or right, using EXIF/XMP metadata-only rotation for oriented JPEGs and lossless `jpegtran` transforms for compatible normal-orientation JPEGs.
- Convert to WebP, AVIF, JPEG, or PNG.
- Select a separate output folder for Resize or Convert.
- Optional metadata removal.
- JPEG conversion flattens transparency onto white instead of black.
- Conversion applies EXIF Orientation before metadata can be removed.
- Animated GIF / multi-page TIFF to JPEG, PNG or AVIF uses the first frame/page only.
- Remembers commonly used Resize, Convert, output-folder, suffix, and parallel-job settings between invocations.
- Batch processing with configurable parallel workers.
- ImageMagick internal threading is limited when several workers are active.
- Atomic output staging: processing writes to a hidden temporary file in the destination directory and the final path is replaced only after a successful result.
- Cancel stops new work, keeps the progress window modal while active workers terminate, and does not commit a partially written original.
- Existing symlink targets are resolved for the atomic commit; dangling output symlinks are refused.
- Best-effort preservation of permissions and Linux user/ACL extended attributes when replacing an existing file.
- Romanian and English application/context-menu strings. Standard Qt button labels depend on the Qt/platform translation catalogs installed by the desktop environment.
- Stale temporary files created by the application are cleaned conservatively.

## Thunar integration

Thunar Custom Actions are stored in:

```text
~/.config/Thunar/uca.xml
```

The installer preserves unrelated actions. It removes only entries carrying the application's own marker, validates the XML before and after modification, creates a timestamped backup only when a change is actually written, keeps only the five newest backups, and writes atomically.

Old `uca.xml` files created by Thunar 1.8.x are supported even when their XML declaration uses the historic invalid attribute order. The declaration is repaired only when the installer actually needs to modify the file.

The four actions use Thunar's `%F` field code for multiple selected files, `<image-files/>` filtering, an explicit supported-extension pattern list, and `<submenu>` grouping. The actions are shown only for JPEG/JFIF, PNG, WebP, AVIF, TIFF, BMP, GIF, HEIC and HEIF files.

```text
Image Tools
  Resize Images...
  Rotate Left 90°
  Rotate Right 90°
  Convert Images...
```

On a Romanian desktop:

```text
Instrumente imagini
  Redimensionează imaginile...
  Rotește la stânga 90°
  Rotește la dreapta 90°
  Convertește imaginile...
```

The Custom Action labels are written into `uca.xml` at install time. Their language is selected using the standard locale priority `LC_ALL`, then `LC_MESSAGES`, then `LANG`. If the desktop language is changed later, run `./install.sh` again to regenerate the menu labels in the new language.

## Requirements on Arch Linux

```bash
sudo pacman -S --needed \
  base-devel cmake qt6-base qt6-tools \
  imagemagick libjpeg-turbo libwebp libheif \
  thunar python
```

`qt6-tools` provides Qt LinguistTools used for the embedded Romanian translation. `libjpeg-turbo` provides `jpegtran`, used for normal-orientation JPEGs when a perfect lossless transform is possible.

ImageMagick 7 must provide the `magick` executable. WebP and AVIF/HEIF support depends on the delegates enabled in the installed ImageMagick package. Before a batch starts, the application refuses output formats that ImageMagick reports as non-writable; this also prevents in-place HEIC/HEIF resize or rotation when an encoder is unavailable.

For X11, `xcb-util-cursor` is recommended for Qt's xcb platform plugin:

```bash
sudo pacman -S --needed xcb-util-cursor
```

The installer treats this as a runtime warning, not a build failure.

## Optional Qt appearance on Xfce

The application uses Qt 6. If Qt applications do not match the rest of Xfce, you can use the GTK 3 Qt platform theme for a closer native appearance:

```bash
QT_QPA_PLATFORMTHEME=gtk3 thunar-image-converter --help
```

On Arch Linux the GTK 3 platform theme plugin is provided with `qt6-base`. With `QT_QPA_PLATFORMTHEME=gtk3`, Qt file/folder dialogs can also use the GTK-integrated appearance.

Alternatively, `qt6ct` can be used to configure the Qt palette, fonts and icon theme. It is optional and has no effect on image processing.

## Install

Run as your normal desktop user:

```bash
chmod +x install.sh
./install.sh
```

Do not run `sudo ./install.sh`. The script asks for elevated privileges only when installing the executable into `/usr/local/bin`.

Before touching `/usr/local/bin`, the installer verifies that the existing Thunar `uca.xml` can be handled safely. It then builds the application, installs the binary and merges the four Custom Actions. If that final merge fails, the previous system binary is restored, or the newly installed one is removed if there was no previous version.

Installed executable:

```text
/usr/local/bin/thunar-image-converter
```

Restart Thunar after installation:

```bash
thunar -q
thunar &
```

Then right-click one or more image files and open `Image Tools` / `Instrumente imagini`.

## Uninstall

Run from the source directory:

```bash
./uninstall.sh
```

The uninstaller identifies managed actions by the hidden `tic-...` unique ID or the legacy description marker, preserving unrelated/manual Custom Actions. If no managed action exists, it leaves `uca.xml` untouched and creates no backup.

## Safety behavior

If an output path is the same file as its source, including JPEG → JPEG or PNG → PNG conversion with "Use original base name", the application asks for explicit confirmation before processing.

All image outputs are written to hidden temporary files in the same directory as the final destination. A successful job is followed by an atomic `rename(2)` commit on Unix. On failure or cancellation the temporary file is removed instead of committing a partially written image.

If an output path would replace another selected source image, or two selected inputs would generate the same output path, the batch is refused before any worker starts.

Hard-linked output files are detected. Atomic replacement changes only the selected directory entry, so the application warns before continuing when an existing destination has multiple hard links.

Metadata preservation when replacing an existing file is best-effort. Failure to copy permissions, ACLs, or user extended attributes is reported as a warning; a valid processed image is not discarded solely because optional filesystem metadata could not be preserved.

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

If `jpegtran` is missing, EXIF/XMP-oriented JPEGs can still use the metadata-only lossless path. Normal-orientation JPEGs continue through ImageMagick and are re-encoded. On Arch Linux, `jpegtran` comes from `libjpeg-turbo`.

For the `jpegtran` path, `-copy all` preserves embedded EXIF thumbnails as-is, so an embedded thumbnail can still show the pre-rotation orientation. `jpegtran` also does not update EXIF `PixelXDimension` / `PixelYDimension` after a 90° physical transform. These limitations do not apply to metadata-only rotation because the stored pixel matrix is unchanged.

## Parallel processing

The default worker count is at most 4 and never exceeds the selected file count or the number of logical processors reported by Qt.

When more than one worker is used, each ImageMagick child process receives:

```text
MAGICK_THREAD_LIMIT=1
```

A conservative per-worker `MAGICK_MEMORY_LIMIT` is also calculated from physical memory when available. This avoids multiplying ImageMagick's own OpenMP parallelism by the number of child processes.

The remembered worker preference is not overwritten when a small current selection temporarily clamps the spin box to fewer jobs.

## Persistent settings

Qt `QSettings` remembers commonly used settings, including Resize mode and dimensions, Convert format and quality, suffix choices, custom output folders, metadata removal and the preferred parallel-job count.

Resize and Convert can both use either the source folder or a remembered custom output folder. If a saved custom folder no longer exists, the next invocation falls back to the source folder.

Canceling or closing the options dialog does not save modified settings. The settings namespace is application-specific (`ThunarImageConverter/thunar-image-converter`) and contains no personal or company identifiers.

## Translation

The Romanian translation source is:

```text
translations/thunar-image-converter_ro.ts
```

CMake compiles and embeds it under `:/i18n`. The application follows `QLocale::system().uiLanguages()` in preference order. If the first preferred language is English, it keeps the built-in English strings rather than falling through to Romanian.

The project translates its own application strings. Standard Qt labels such as OK, Cancel and Show Details are translated only when the corresponding Qt/platform translation catalog is installed.

## Manual build

```bash
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build
```

Examples:

```bash
./build/thunar-image-converter --resize image1.jpg image2.png
./build/thunar-image-converter --rotate-right photo.jpg
./build/thunar-image-converter --convert image1.jpg
```

## Current limitations

- The application is intentionally exposed through Thunar Custom Actions and is not installed as a standalone desktop launcher.

## License

Thunar Image Converter is licensed under the GNU General Public License v3.0 or later.

See [LICENSE](LICENSE) for the full license text.
