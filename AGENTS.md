# AGENTS.md

Guidelines for coding agents and contributors working on Thunar Image Converter. Read [README.md](README.md) for the user-facing behaviour; this file covers how to change the code without breaking it.

## Project in one paragraph

A single Rust binary (GTK 4 UI) launched from Xfce Thunar Custom Actions. It plans a batch of ImageMagick / `jpegtran` jobs for selected images or folders, runs them in parallel worker threads, and commits every result atomically. It also manages its own entries in Thunar's `uca.xml` (`--uca check|install|remove`).

## Build, test, lint

```bash
cargo build --release
cargo test                          # unit tests + tests/batch.rs (real ImageMagick)
cargo clippy --all-targets          # must report no warnings
cargo fmt                           # rustfmt.toml: max_width = 120
UPDATE_POT=1 cargo test --lib template_is_up_to_date   # after changing UI strings
```

- Rust 1.92+ (`rust-version` in `Cargo.toml`), GTK 4.10+, ImageMagick 7 (`magick`). `jpegtran` (libjpeg-turbo) is optional.
- `tests/batch.rs` skips itself when `magick` is missing; with ImageMagick installed it must pass.
- `cargo build` needs no network access beyond the crates in `Cargo.lock`; translations come from `po/` via `build.rs`.
- `install.sh` builds with `--locked`: when you change dependencies or the version, commit the updated `Cargo.lock`.
- Do not test against the user's real configuration. Use `--uca-file <tmp>/uca.xml` and `XDG_CONFIG_HOME=<tmp>` (settings live in `$XDG_CONFIG_HOME/ThunarImageConverter/thunar-image-converter.conf`).
- GUI checks can run headless: start `Xvfb :99`, run the binary with `DISPLAY=:99 GDK_BACKEND=x11`, and capture with `import -window root`. Run Thunar for such tests only as `dbus-run-session -- thunar`, so it cannot attach to the user's running Thunar instance.

## Architecture

| Module | Responsibility |
|---|---|
| `src/main.rs` | Entry point, dispatch of `cli::Command` |
| `src/cli.rs` | Argument parsing (before GTK init), `file://` URLs, split into files and folders |
| `src/scan.rs` | Collecting images inside selected folders |
| `src/plan.rs` | Pure planning: output paths, ImageMagick arguments, JPEG decode hint, output analysis, `Job` construction |
| `src/runner.rs` | Worker threads, process spawning and cancellation, fallback, atomic commit, staging cleanup |
| `src/jpeg.rs` | JPEG marker parser: EXIF/XMP orientation, frame size, metadata-only rotation |
| `src/magick.rs` | ImageMagick discovery, coder probing, stale staging cleanup, memory limits |
| `src/uca.rs` | `uca.xml` manager (validate, install, remove, backups, atomic write) |
| `src/settings.rs` | QSettings-compatible INI storage (shared with 0.4.x) |
| `src/i18n.rs` | Translation lookup (`tr`, `trn`, `tr_in`, `fill`), language selection, template and catalog tests |
| `src/i18n/po.rs` | gettext `.po` reader and plural-form expression evaluator |
| `build.rs` | Embeds every `po/*.po` file (generates `CATALOGS`) |
| `po/` | `thunar-image-converter.pot` template (generated) and one `<language>.po` per translation |
| `src/ui/` | GTK dialog (`dialog.rs`), progress window, message boxes |

Data flow: `cli::local_inputs` → `ui::Dialog` → (`scan::collect_images` → `plan::without_previous_outputs`) → `plan::analyze_outputs` → confirmations → `plan::build_jobs` → `runner::Batch` → `Summary` report.

`plan.rs` must stay free of UI code. Anything that touches the file system for every file runs in `gio::spawn_blocking`, never on the GTK main loop.

## Invariants you must keep

**Atomic output.** Every job writes to a hidden staging file (`.thunar-image-converter-<pid>-<uuid>[.ext]`) in the destination directory, and `rename(2)` replaces the final path only after success. Never write to a final path directly, and never commit after a cancellation. Staging names must keep the `STAGING_PREFIX` + PID + UUID format: stale cleanup (`magick::cleanup_stale_temporary_outputs`) and sibling cleanup (`runner::cleanup_temporary_outputs`) rely on it.

**Cancellation and process groups.** Children are spawned in their own process group and registered under the same lock as the cancel flag. They are unregistered before they are reaped (`waitid(WNOWAIT)`), so a signal can never reach a recycled PID. Keep this ordering.

**Safety checks run before any worker starts.** Dangling output symlinks, duplicate outputs and outputs that replace another selected source are refused. Source overwrites, existing outputs and hard links need confirmation. Folder-scanned inputs go through exactly the same checks.

**`uca.xml` handling.** Unrelated actions must be preserved byte for byte. Managed actions are recognised only by a `tic-` unique ID or the legacy `MARKER` description. Validate before and after a change, back up only when something is written, and write atomically. Changing the number or kind of managed actions means updating the tests in `uca.rs`, the README and `install.sh`/`uninstall.sh` messages.

**JPEG decode hint.** `plan::jpeg_decode_hint` must never return a hint that makes ImageMagick enlarge the image while decoding (it does when the hint exceeds the image) or that decodes below 2× the final size. The worker adds it only to the primary ImageMagick command, never to the fallback.

**Lossless rotation.** The same parser (`jpeg::parse`) decides and performs metadata-only rotation. Never rewrite ambiguous or malformed EXIF/XMP.

## Performance rules

Batches of tens of thousands of files are a supported use case (folders of shop product images).

- No O(N²) work over the file list. Use `HashSet`/`HashMap` for dedup and membership tests; `fsutil::dedup_preserving_order` is linear and requires `Eq + Hash`.
- Do not call `fs::canonicalize` per file in loops. Use `fsutil::IdentityCache`, which resolves each parent directory once.
- Per-file content inspection (headers, sniffing) belongs in the workers, where it runs in parallel and warms the page cache for ImageMagick, not in the planning loop.
- List a directory once per batch, not once per job.
- When more than one worker runs, each ImageMagick child gets `MAGICK_THREAD_LIMIT=1` and a memory limit. Keep that, or the CPU is oversubscribed.
- After changing planning code, measure with about 30,000 empty `*.jpg` files in a few folders (planning does not decode images). Preparation should stay around one second.

## User-interface strings and translations

Translations are gettext `.po` files in `po/`, embedded at build time by `build.rs`. Never put translated text in Rust code.

- Wrap every user-visible string in `tr("...")`, or in `trn("one", "other", n)` for counts written as `%n`. Use `fill(template, &[..])` for `%1`, `%2` placeholders, and never build sentences by concatenation. The first argument must be a plain string literal (no raw strings, no constants), because the template is extracted from the sources.
- Thunar menu labels go through `tr_in(catalog, "...")` in `uca::labels`. They are written into `uca.xml` at install time, in the language of `LC_ALL`/`LC_MESSAGES`/`LANG`.
- After adding or changing a string:
  1. Regenerate the template with `UPDATE_POT=1 cargo test --lib template_is_up_to_date`. The test fails while `po/thunar-image-converter.pot` is stale.
  2. Merge the template into every translation: `for f in po/*.po; do msgmerge --update --backup=none "$f" po/thunar-image-converter.pot; done`.
  3. Translate the new entry in `po/ro.po`. Romanian must stay complete (`romanian_translation_is_complete`). Other languages may lag behind: untranslated or `fuzzy` entries fall back to English. If you can, translate them too, otherwise leave them for their translators.
- `every_catalog_is_valid` checks every `.po` file: it must parse, be UTF-8, have a `Language:` header equal to the file name, have a plural rule valid for all counts and complete plural forms, and keep the `%1`–`%9` placeholders. Keep it passing. `msgfmt --check po/<code>.po` is a useful second opinion.
- A new language is a new file `po/<code>.po` copied from the template. No Rust change is needed; `build.rs` picks it up.
- Do not hand-edit the `.pot` file.
- User-facing documentation (README, this file, code comments) is written in English.

## Conventions

- Run `cargo fmt` and keep `cargo clippy --all-targets` warning-free.
- Every `unsafe` block carries a `// SAFETY:` comment.
- New behaviour gets a test. Pure logic goes in a unit test next to the code. Anything that runs ImageMagick goes in `tests/batch.rs`, using the `magick_or_skip()` pattern.
- Tests create their files in a unique folder under `std::env::temp_dir()` and remove it afterwards.
- Destructive confirmations use `message::confirm` (Cancel is the default). Questions where continuing is expected use `message::ask`.
- Settings keys are shared with the 0.4.x Qt release (`resize/...`, `convert/...`, `rotate/...`, `processing/...`). Do not rename existing keys.
- Remember settings only after a batch passed validation and confirmations, never on Cancel.
