// SPDX-License-Identifier: GPL-3.0-or-later
//! The options dialog shown for each Thunar Custom Action.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gio, glib};

use crate::fsutil;
use crate::i18n::{fill, tr, trn};
use crate::magick;
use crate::plan::{self, Mode, Options, OutputFormat, ResizeMode};
use crate::runner::Summary;
use crate::scan;
use crate::settings::Settings;

use super::{message, progress};

const MAX_DIMENSION: f64 = 100_000.0;
const DETAILS_LIMIT: usize = 6000;
/// Names listed in a warning before the rest is summarized.
const LIST_LIMIT: usize = 15;

struct ResizeWidgets {
    mode: gtk::DropDown,
    width: gtk::SpinButton,
    height: gtk::SpinButton,
    only_shrink: gtk::CheckButton,
    hint: gtk::Label,
}

struct ConvertWidgets {
    format: gtk::DropDown,
    quality: gtk::SpinButton,
    quality_label: gtk::Label,
    strip_metadata: gtk::CheckButton,
}

struct FolderWidgets {
    same: gtk::CheckButton,
    entry: gtk::Entry,
    browse: gtk::Button,
    path: RefCell<Option<PathBuf>>,
}

pub struct Dialog {
    window: gtk::ApplicationWindow,
    mode: Mode,
    /// Individually selected images.
    files: Vec<PathBuf>,
    /// Selected folders whose images are collected when processing starts.
    folders: Vec<PathBuf>,
    include_subfolders: Option<gtk::CheckButton>,
    exit_code: Rc<Cell<i32>>,
    resize: Option<ResizeWidgets>,
    convert: Option<ConvertWidgets>,
    no_suffix: gtk::CheckButton,
    overwrite_hint: Option<gtk::Label>,
    suffix: gtk::Entry,
    folder: Option<FolderWidgets>,
    parallel_jobs: gtk::SpinButton,
    process: gtk::Button,
    cancel: gtk::Button,
    last_width: Cell<i64>,
    last_height: Cell<i64>,
    updating_resize_ui: Cell<bool>,
    busy: Cell<bool>,
}

fn group(title: &str, child: &impl IsA<gtk::Widget>) -> gtk::Frame {
    let label = gtk::Label::new(None);
    label.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(title)));
    gtk::Frame::builder().label_widget(&label).child(child).build()
}

fn form() -> gtk::Grid {
    gtk::Grid::builder()
        .row_spacing(8)
        .column_spacing(12)
        .margin_top(10)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build()
}

fn form_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label
}

struct Rows<'a> {
    grid: &'a gtk::Grid,
    row: i32,
}

impl Rows<'_> {
    fn labeled(&mut self, label: &gtk::Label, widget: &impl IsA<gtk::Widget>) {
        widget.set_hexpand(true);
        label.set_mnemonic_widget(Some(widget));
        self.grid.attach(label, 0, self.row, 1, 1);
        self.grid.attach(widget, 1, self.row, 1, 1);
        self.row += 1;
    }

    fn full(&mut self, widget: &impl IsA<gtk::Widget>) {
        self.grid.attach(widget, 0, self.row, 2, 1);
        self.row += 1;
    }
}

/// Default number of parallel jobs: one per logical CPU. Every ImageMagick
/// child is limited to a single thread when more than one job runs, so this
/// keeps all cores busy without oversubscribing them.
fn default_parallel_jobs() -> i64 {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).max(1) as i64
}

/// At most [`LIST_LIMIT`] lines, then "... and N more".
fn list_preview(items: &[String]) -> String {
    let mut lines: Vec<String> = items.iter().take(LIST_LIMIT).cloned().collect();
    if items.len() > LIST_LIMIT {
        lines.push(trn("... and %n more", "... and %n more", (items.len() - LIST_LIMIT) as u64));
    }
    lines.join("\n")
}

fn hint_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_max_width_chars(56);
    label.add_css_class("dim-label");
    label
}

fn parse_spin_text(text: &str, unit: &str, allow_auto: bool) -> Option<f64> {
    let trimmed = text.trim();
    if allow_auto && (trimmed.eq_ignore_ascii_case("auto") || trimmed.to_lowercase() == tr("Auto").to_lowercase()) {
        return Some(0.0);
    }
    let number = trimmed.strip_suffix(unit.trim()).unwrap_or(trimmed).trim();
    number.parse::<f64>().ok().map(f64::round)
}

fn pixel_text(value: f64) -> String {
    if value <= 0.0 {
        tr("Auto").to_owned()
    } else {
        format!("{}{}", value as i64, tr(" px"))
    }
}

fn pixel_spin(initial: f64) -> gtk::SpinButton {
    let spin = gtk::SpinButton::with_range(0.0, MAX_DIMENSION, 1.0);
    // with_range() enables numeric mode, which would filter out "px"/"Auto".
    spin.set_numeric(false);
    spin.set_digits(0);
    spin.set_width_chars(10);
    spin.set_value(initial);
    spin.connect_output(|spin| {
        spin.set_text(&pixel_text(spin.value()));
        glib::Propagation::Stop
    });
    spin.connect_input(|spin| Some(parse_spin_text(&spin.text(), "px", true).ok_or(())));
    spin.set_text(&pixel_text(spin.value()));
    spin
}

fn percent_spin(initial: f64) -> gtk::SpinButton {
    let spin = gtk::SpinButton::with_range(1.0, 100.0, 1.0);
    spin.set_numeric(false);
    spin.set_digits(0);
    spin.set_width_chars(6);
    spin.set_value(initial);
    spin.connect_output(|spin| {
        spin.set_text(&format!("{}%", spin.value() as i64));
        glib::Propagation::Stop
    });
    spin.connect_input(|spin| Some(parse_spin_text(&spin.text(), "%", false).ok_or(())));
    spin.set_text(&format!("{}%", spin.value() as i64));
    spin
}

fn dropdown(labels: &[&str]) -> gtk::DropDown {
    gtk::DropDown::from_strings(labels)
}

impl Dialog {
    pub fn build(
        app: &gtk::Application,
        mode: Mode,
        files: Vec<PathBuf>,
        folders: Vec<PathBuf>,
        exit_code: Rc<Cell<i32>>,
    ) -> Rc<Dialog> {
        let title = match mode {
            Mode::Resize => tr("Resize Images"),
            Mode::RotateLeft => tr("Rotate Images Left"),
            Mode::RotateRight => tr("Rotate Images Right"),
            Mode::Convert => tr("Convert Images"),
        };
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(title)
            .default_width(480)
            .icon_name("image-x-generic")
            .build();

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(14)
            .margin_top(16)
            .margin_bottom(16)
            .margin_start(16)
            .margin_end(16)
            .build();

        let mut selection = Vec::new();
        if !folders.is_empty() {
            selection.push(match folders.as_slice() {
                [folder] => fill(tr("Folder: %1"), &[&fsutil::file_name_lossy(folder)]),
                _ => trn("%n folder selected", "%n folders selected", folders.len() as u64),
            });
        }
        if !files.is_empty() || folders.is_empty() {
            selection.push(trn("%n image selected", "%n images selected", files.len() as u64));
        }
        let summary = gtk::Label::new(Some(&selection.join("\n")));
        summary.set_xalign(0.0);
        summary.set_selectable(true);
        summary.set_can_focus(false);
        content.append(&summary);

        let include_subfolders = (!folders.is_empty()).then(|| {
            let column = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(8)
                .margin_top(10)
                .margin_bottom(12)
                .margin_start(12)
                .margin_end(12)
                .build();
            let check = gtk::CheckButton::with_label(tr("Include subfolders"));
            check.set_active(true);
            column.append(&check);
            if mode.has_output_folder() {
                column.append(&hint_label(tr(
                    "With a separate output folder, the subfolder structure is recreated there.",
                )));
            }
            content.append(&group(tr("Source"), &column));
            check
        });

        let resize = (mode == Mode::Resize).then(|| Self::build_resize(&content));
        if mode.is_rotation() {
            Self::build_rotate(&content, mode);
        }
        let convert = (mode == Mode::Convert).then(|| Self::build_convert(&content));

        // Output
        let output_grid = form();
        let mut rows = Rows { grid: &output_grid, row: 0 };
        let no_suffix = gtk::CheckButton::with_label(if mode.has_output_folder() {
            tr("Use original base name (no suffix)")
        } else {
            tr("Overwrite original files")
        });
        rows.full(&no_suffix);

        let overwrite_hint = (mode == Mode::Resize).then(|| {
            let hint = hint_label(tr("Original files will be replaced."));
            hint.remove_css_class("dim-label");
            hint.add_css_class("warning");
            hint.set_visible(false);
            rows.full(&hint);
            hint
        });

        let suffix = gtk::Entry::new();
        suffix.set_text(mode.default_suffix());
        suffix.set_activates_default(true);
        rows.labeled(&form_label(tr("Filename suffix:")), &suffix);

        let folder = mode.has_output_folder().then(|| {
            let same = gtk::CheckButton::with_label(tr("Same folder as source"));
            same.set_active(true);
            rows.full(&same);

            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let entry = gtk::Entry::new();
            entry.set_editable(false);
            entry.set_hexpand(true);
            entry.set_placeholder_text(Some(tr("Choose an output folder")));
            entry.set_sensitive(false);
            let browse = gtk::Button::with_label(tr("Browse..."));
            browse.set_sensitive(false);
            row.append(&entry);
            row.append(&browse);
            rows.labeled(&form_label(tr("Output folder:")), &row);
            FolderWidgets { same, entry, browse, path: RefCell::new(None) }
        });
        content.append(&group(tr("Output"), &output_grid));

        // Processing
        let processing_grid = form();
        let mut rows = Rows { grid: &processing_grid, row: 0 };
        // The image count of selected folders is only known once they are
        // scanned, so they allow every core.
        let selected_images = if folders.is_empty() { files.len().max(1) } else { usize::MAX };
        let maximum_jobs = (default_parallel_jobs() as usize).min(selected_images).max(1);
        let parallel_jobs = gtk::SpinButton::with_range(1.0, maximum_jobs as f64, 1.0);
        parallel_jobs.set_digits(0);
        parallel_jobs.set_numeric(true);
        parallel_jobs.set_value(maximum_jobs as f64);
        parallel_jobs.set_tooltip_text(Some(tr("Number of image-processing jobs allowed to run at the same time.")));
        parallel_jobs.set_halign(gtk::Align::Start);
        let jobs_label = form_label(tr("Parallel jobs:"));
        rows.labeled(&jobs_label, &parallel_jobs);
        parallel_jobs.set_hexpand(false);
        content.append(&group(tr("Processing"), &processing_grid));

        // Buttons
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label(tr("Cancel"));
        let process = gtk::Button::with_label(tr("Process"));
        process.add_css_class("suggested-action");
        buttons.append(&cancel);
        buttons.append(&process);
        content.append(&buttons);

        window.set_child(Some(&content));
        window.set_default_widget(Some(&process));

        let dialog = Rc::new(Dialog {
            window,
            mode,
            files,
            folders,
            include_subfolders,
            exit_code,
            resize,
            convert,
            no_suffix,
            overwrite_hint,
            suffix,
            folder,
            parallel_jobs,
            process,
            cancel,
            last_width: Cell::new(1920),
            last_height: Cell::new(1080),
            updating_resize_ui: Cell::new(false),
            busy: Cell::new(false),
        });

        Self::connect_signals(&dialog);
        dialog.load_settings();
        dialog.update_overwrite_hint();
        dialog.window.present();
        dialog.process.grab_focus();
        dialog
    }

    fn build_resize(content: &gtk::Box) -> ResizeWidgets {
        let grid = form();
        let mut rows = Rows { grid: &grid, row: 0 };
        let labels: Vec<&str> = ResizeMode::ALL.iter().map(|m| m.label()).collect();
        let mode = dropdown(&labels);
        let width = pixel_spin(1920.0);
        let height = pixel_spin(0.0);
        let only_shrink = gtk::CheckButton::with_label(tr("Do not enlarge smaller images"));
        only_shrink.set_active(true);
        let hint = hint_label("");

        rows.labeled(&form_label(tr("Resize mode:")), &mode);
        rows.labeled(&form_label(tr("Width:")), &width);
        rows.labeled(&form_label(tr("Height:")), &height);
        rows.full(&only_shrink);
        rows.full(&hint);
        content.append(&group(tr("Resize"), &grid));
        ResizeWidgets { mode, width, height, only_shrink, hint }
    }

    fn build_rotate(content: &gtk::Box, mode: Mode) {
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_top(10)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        let direction = if mode == Mode::RotateLeft { tr("90° counter-clockwise") } else { tr("90° clockwise") };
        let description = form_label(&fill(tr("Rotate each selected image %1."), &[&direction]));
        description.set_wrap(true);
        column.append(&description);

        let hint = if magick::jpegtran().is_none() {
            tr("JPEG files with non-normal EXIF Orientation are rotated losslessly by updating metadata when XMP Orientation is absent or matches EXIF. For other JPEG files, jpegtran was not found, so ImageMagick will re-encode them.")
        } else {
            tr("JPEG files with non-normal EXIF Orientation are rotated losslessly by updating metadata when XMP Orientation is absent or matches EXIF. Other JPEG files use jpegtran when possible and fall back to ImageMagick only when necessary.")
        };
        column.append(&hint_label(hint));
        content.append(&group(tr("Rotation"), &column));
    }

    fn build_convert(content: &gtk::Box) -> ConvertWidgets {
        let grid = form();
        let mut rows = Rows { grid: &grid, row: 0 };
        let labels: Vec<&str> = OutputFormat::ALL.iter().map(|f| f.label()).collect();
        let format = dropdown(&labels);
        let quality = percent_spin(85.0);
        quality.set_hexpand(false);
        let quality_label = form_label(tr("Quality:"));
        let strip_metadata = gtk::CheckButton::with_label(tr("Remove EXIF and other metadata"));

        rows.labeled(&form_label(tr("Format:")), &format);
        rows.labeled(&quality_label, &quality);
        rows.full(&strip_metadata);
        rows.full(&hint_label(tr("Removing metadata also removes embedded ICC color profiles.")));
        content.append(&group(tr("Conversion"), &grid));
        ConvertWidgets { format, quality, quality_label, strip_metadata }
    }

    fn connect_signals(this: &Rc<Dialog>) {
        let weak = Rc::downgrade(this);
        let with = move |f: fn(&Rc<Dialog>)| {
            let weak: Weak<Dialog> = weak.clone();
            move || {
                if let Some(dialog) = weak.upgrade() {
                    f(&dialog);
                }
            }
        };

        if let Some(resize) = &this.resize {
            let weak = Rc::downgrade(this);
            resize.width.connect_value_changed(move |spin| {
                if let Some(dialog) = weak.upgrade() {
                    let value = spin.value_as_int();
                    if !dialog.updating_resize_ui.get() && value > 0 {
                        dialog.last_width.set(i64::from(value));
                    }
                }
            });
            let weak = Rc::downgrade(this);
            resize.height.connect_value_changed(move |spin| {
                if let Some(dialog) = weak.upgrade() {
                    let value = spin.value_as_int();
                    if !dialog.updating_resize_ui.get() && value > 0 {
                        dialog.last_height.set(i64::from(value));
                    }
                }
            });
            let update = with(|d| d.update_ui_for_resize_mode());
            resize.mode.connect_selected_notify(move |_| update());
        }

        if let Some(convert) = &this.convert {
            let update = with(|d| d.update_ui_for_format());
            convert.format.connect_selected_notify(move |_| update());
        }

        {
            let update = with(|d| {
                d.suffix.set_sensitive(!d.no_suffix.is_active());
                d.update_overwrite_hint();
            });
            this.no_suffix.connect_toggled(move |_| update());
        }

        if let Some(folder) = &this.folder {
            let update = with(|d| {
                if let Some(folder) = &d.folder {
                    let custom = !folder.same.is_active();
                    folder.entry.set_sensitive(custom);
                    folder.browse.set_sensitive(custom);
                }
                d.update_overwrite_hint();
            });
            folder.same.connect_toggled(move |_| update());

            let weak = Rc::downgrade(this);
            folder.browse.connect_clicked(move |_| {
                if let Some(dialog) = weak.upgrade() {
                    glib::spawn_future_local(dialog.choose_output_folder());
                }
            });
        }

        {
            let weak = Rc::downgrade(this);
            this.process.connect_clicked(move |_| {
                if let Some(dialog) = weak.upgrade() {
                    glib::spawn_future_local(dialog.process_images());
                }
            });
        }
        {
            let close = with(|d| d.window.close());
            this.cancel.connect_clicked(move |_| close());
        }
        {
            // Keep the dialog alive while a batch is running; the progress
            // window owns cancellation.
            let weak = Rc::downgrade(this);
            this.window.connect_close_request(move |_| match weak.upgrade() {
                Some(dialog) if dialog.busy.get() => glib::Propagation::Stop,
                _ => glib::Propagation::Proceed,
            });
        }
        message::close_on_escape(this.window.upcast_ref());
    }

    fn update_ui_for_resize_mode(&self) {
        let Some(resize) = &self.resize else {
            return;
        };
        self.updating_resize_ui.set(true);
        match self.resize_mode() {
            ResizeMode::Width => {
                resize.width.set_sensitive(true);
                if resize.width.value_as_int() == 0 {
                    resize.width.set_value(self.last_width.get() as f64);
                }
                resize.height.set_value(0.0);
                resize.height.set_sensitive(false);
                resize.hint.set_text(tr(
                    "Height is calculated automatically for each image so its aspect ratio is preserved.",
                ));
            }
            ResizeMode::Height => {
                resize.height.set_sensitive(true);
                if resize.height.value_as_int() == 0 {
                    resize.height.set_value(self.last_height.get() as f64);
                }
                resize.width.set_value(0.0);
                resize.width.set_sensitive(false);
                resize
                    .hint
                    .set_text(tr("Width is calculated automatically for each image so its aspect ratio is preserved."));
            }
            ResizeMode::Fit => {
                resize.width.set_sensitive(true);
                resize.height.set_sensitive(true);
                if resize.width.value_as_int() == 0 {
                    resize.width.set_value(self.last_width.get() as f64);
                }
                if resize.height.value_as_int() == 0 {
                    resize.height.set_value(self.last_height.get() as f64);
                }
                resize.hint.set_text(tr("Each image is fitted inside this box while preserving its aspect ratio."));
            }
        }
        self.updating_resize_ui.set(false);
    }

    fn update_ui_for_format(&self) {
        if let Some(convert) = &self.convert {
            let relevant = self.format().uses_quality();
            convert.quality.set_sensitive(relevant);
            convert.quality_label.set_sensitive(relevant);
        }
    }

    fn update_overwrite_hint(&self) {
        if let Some(hint) = &self.overwrite_hint {
            let same_folder = self.folder.as_ref().is_some_and(|f| f.same.is_active());
            hint.set_visible(self.mode == Mode::Resize && self.no_suffix.is_active() && same_folder);
        }
    }

    fn resize_mode(&self) -> ResizeMode {
        self.resize
            .as_ref()
            .and_then(|r| ResizeMode::ALL.get(r.mode.selected() as usize).copied())
            .unwrap_or(ResizeMode::Width)
    }

    fn format(&self) -> OutputFormat {
        self.convert
            .as_ref()
            .and_then(|c| OutputFormat::ALL.get(c.format.selected() as usize).copied())
            .unwrap_or(OutputFormat::Webp)
    }

    /// Snapshot of the current dialog state.
    fn options(&self) -> Options {
        let mut options = Options::new(self.mode);
        if let Some(resize) = &self.resize {
            resize.width.update();
            resize.height.update();
            options.resize_mode = self.resize_mode();
            options.width = resize.width.value_as_int().max(0) as u32;
            options.height = resize.height.value_as_int().max(0) as u32;
            options.only_shrink = resize.only_shrink.is_active();
        }
        if let Some(convert) = &self.convert {
            convert.quality.update();
            options.format = self.format();
            options.quality = convert.quality.value_as_int().clamp(1, 100) as u32;
            options.strip_metadata = convert.strip_metadata.is_active();
        }
        options.no_suffix = self.no_suffix.is_active();
        options.suffix = self.suffix.text().to_string();
        match &self.folder {
            Some(folder) => {
                options.same_output_folder = folder.same.is_active();
                options.output_directory = folder.path.borrow().clone();
            }
            None => options.same_output_folder = true,
        }
        self.parallel_jobs.update();
        options.parallel_jobs = self.parallel_jobs.value_as_int().max(1) as usize;
        options
    }

    fn settings_prefix(&self) -> &'static str {
        match self.mode {
            Mode::Resize => "resize/",
            Mode::Convert => "convert/",
            Mode::RotateLeft | Mode::RotateRight => "rotate/",
        }
    }

    fn maximum_jobs(&self) -> i64 {
        self.parallel_jobs.adjustment().upper() as i64
    }

    fn load_settings(&self) {
        let settings = Settings::load();
        let maximum_jobs = self.maximum_jobs();
        let saved_jobs = settings.int("processing/parallelJobs", default_parallel_jobs());
        self.parallel_jobs.set_value(saved_jobs.clamp(1, maximum_jobs.max(1)) as f64);
        if let Some(check) = &self.include_subfolders {
            check.set_active(settings.bool("processing/includeSubfolders", true));
        }

        let set_no_suffix = |key: &str| {
            let no_suffix = settings.bool(key, false);
            self.no_suffix.set_active(no_suffix);
            self.suffix.set_sensitive(!no_suffix);
        };

        match self.mode {
            Mode::Resize => {
                if let Some(resize) = &self.resize {
                    self.last_width.set(settings.int("resize/width", 1920).max(1));
                    self.last_height.set(settings.int("resize/height", 1080).max(1));
                    resize.width.set_value(self.last_width.get() as f64);
                    resize.height.set_value(self.last_height.get() as f64);
                    if let Some(index) = ResizeMode::from_key(&settings.string("resize/mode", "width"))
                        .and_then(|m| ResizeMode::ALL.iter().position(|x| *x == m))
                    {
                        resize.mode.set_selected(index as u32);
                    }
                    resize.only_shrink.set_active(settings.bool("resize/onlyShrink", true));
                }
                self.suffix.set_text(&settings.string("resize/suffix", "_resized"));
                set_no_suffix("resize/useOriginalBaseName");
                self.update_ui_for_resize_mode();
            }
            Mode::Convert => {
                if let Some(convert) = &self.convert {
                    if let Some(index) = OutputFormat::from_key(&settings.string("convert/format", "webp"))
                        .and_then(|f| OutputFormat::ALL.iter().position(|x| *x == f))
                    {
                        convert.format.set_selected(index as u32);
                    }
                    convert.quality.set_value(settings.int("convert/quality", 85).clamp(1, 100) as f64);
                    convert.strip_metadata.set_active(settings.bool("convert/removeMetadata", false));
                }
                set_no_suffix("convert/useOriginalBaseName");
                self.suffix.set_text(&settings.string("convert/suffix", "_converted"));
                self.update_ui_for_format();
            }
            Mode::RotateLeft | Mode::RotateRight => {
                self.suffix.set_text(&settings.string("rotate/suffix", "_rotated"));
                set_no_suffix("rotate/overwriteOriginal");
            }
        }

        if let Some(folder) = &self.folder {
            let prefix = self.settings_prefix();
            let raw = settings.string(&format!("{prefix}outputDirectory"), "");
            let saved = (!raw.is_empty()).then(|| fsutil::clean_path(Path::new(&raw)));
            let valid = saved.as_ref().is_some_and(|p| p.is_dir());
            let use_source = settings.bool(&format!("{prefix}sameOutputFolder"), true);

            if valid {
                let path = saved.expect("valid implies some");
                folder.entry.set_text(&path.to_string_lossy());
                *folder.path.borrow_mut() = Some(path);
            } else {
                folder.entry.set_text("");
                *folder.path.borrow_mut() = None;
            }
            // A remembered destination that no longer exists falls back to
            // the source folder instead of failing unexpectedly.
            folder.same.set_active(use_source || !valid);
        }
    }

    fn save_settings(&self) {
        let mut settings = Settings::load();

        let key = "processing/parallelJobs";
        let saved_preference = settings.int(key, default_parallel_jobs()).max(1);
        let displayed_from_saved = saved_preference.clamp(1, self.maximum_jobs().max(1));
        let current = i64::from(self.parallel_jobs.value_as_int());
        // A small selection temporarily lowers the maximum; that clamp is
        // not the user's new preference. Explicit changes are stored.
        if current != displayed_from_saved {
            settings.set_int(key, current);
        }

        if let Some(check) = &self.include_subfolders {
            settings.set_bool("processing/includeSubfolders", check.is_active());
        }

        let prefix = self.settings_prefix();
        match self.mode {
            Mode::Resize => {
                settings.set("resize/mode", self.resize_mode().key());
                settings.set_int("resize/width", self.last_width.get());
                settings.set_int("resize/height", self.last_height.get());
                if let Some(resize) = &self.resize {
                    settings.set_bool("resize/onlyShrink", resize.only_shrink.is_active());
                }
                settings.set("resize/suffix", self.suffix.text().as_str());
                settings.set_bool("resize/useOriginalBaseName", self.no_suffix.is_active());
            }
            Mode::Convert => {
                settings.set("convert/format", self.format().key());
                if let Some(convert) = &self.convert {
                    settings.set_int("convert/quality", i64::from(convert.quality.value_as_int()));
                    settings.set_bool("convert/removeMetadata", convert.strip_metadata.is_active());
                }
                settings.set_bool("convert/useOriginalBaseName", self.no_suffix.is_active());
                settings.set("convert/suffix", self.suffix.text().as_str());
            }
            Mode::RotateLeft | Mode::RotateRight => {
                settings.set("rotate/suffix", self.suffix.text().as_str());
                settings.set_bool("rotate/overwriteOriginal", self.no_suffix.is_active());
            }
        }
        if let Some(folder) = &self.folder {
            settings.set_bool(&format!("{prefix}sameOutputFolder"), folder.same.is_active());
            if let Some(path) = folder.path.borrow().as_ref() {
                settings.set(&format!("{prefix}outputDirectory"), path.to_string_lossy());
            }
        }

        if let Err(err) = settings.save() {
            eprintln!("thunar-image-converter: could not save settings: {err}");
        }
    }

    async fn choose_output_folder(self: Rc<Self>) {
        let Some(folder) = &self.folder else {
            return;
        };
        let start = folder
            .path
            .borrow()
            .clone()
            .or_else(|| self.folders.first().and_then(|f| f.parent().map(Path::to_path_buf)))
            .or_else(|| self.files.first().and_then(|f| f.parent().map(Path::to_path_buf)));

        let chooser = gtk::FileDialog::builder().title(tr("Choose Output Folder")).modal(true).build();
        if let Some(start) = start {
            chooser.set_initial_folder(Some(&gio::File::for_path(start)));
        }
        if let Ok(file) = chooser.select_folder_future(Some(&self.window)).await {
            if let Some(path) = file.path() {
                let path = fsutil::clean_path(&path);
                folder.entry.set_text(&path.to_string_lossy());
                *folder.path.borrow_mut() = Some(path);
            }
        }
    }

    fn set_waiting(&self, waiting: bool) {
        self.window.set_cursor_from_name(waiting.then_some("wait"));
    }

    async fn process_images(self: Rc<Self>) {
        if self.busy.replace(true) {
            return;
        }
        let accepted = self.process_images_inner().await;
        self.set_waiting(false);
        self.busy.set(false);
        if accepted {
            self.exit_code.set(0);
            self.window.close();
        }
    }

    /// Validation, confirmations, job planning and execution.
    /// Returns `true` when the dialog should be accepted (closed).
    async fn process_images_inner(&self) -> bool {
        let parent: &gtk::Window = self.window.upcast_ref();

        let Some(magick_program) = magick::executable() else {
            message::error(
                Some(parent),
                tr("ImageMagick not found"),
                tr("The 'magick' executable was not found in PATH.\n\nInstall ImageMagick 7 and try again."),
            )
            .await;
            return false;
        };

        let mut options = self.options();
        options.source_roots = self.folders.clone();

        if !options.no_suffix {
            if options.suffix.trim().is_empty() {
                message::warning(
                    parent,
                    tr("Missing suffix"),
                    tr("Choose a filename suffix or enable the no-suffix/overwrite option."),
                    None,
                )
                .await;
                return false;
            }
            if options.suffix.contains('/') {
                message::warning(parent, tr("Invalid suffix"), tr("The filename suffix cannot contain '/'."), None)
                    .await;
                return false;
            }
        }

        if options.mode == Mode::Resize {
            let invalid_width = options.resize_mode.uses_width() && options.width == 0;
            let invalid_height = options.resize_mode.uses_height() && options.height == 0;
            if invalid_width || invalid_height {
                message::warning(
                    parent,
                    tr("Invalid resize size"),
                    tr("Width and height used by the selected resize mode must be greater than zero."),
                    None,
                )
                .await;
                return false;
            }
        }

        let custom_output = options.mode.has_output_folder() && !options.same_output_folder;
        if custom_output {
            let Some(directory) = options.output_directory.as_deref() else {
                message::warning(
                    parent,
                    tr("Output folder required"),
                    tr("Choose an output folder or enable 'Same folder as source'."),
                    None,
                )
                .await;
                return false;
            };
            if !directory.is_dir() {
                message::warning(
                    parent,
                    tr("Invalid output folder"),
                    tr("The selected output folder does not exist."),
                    None,
                )
                .await;
                return false;
            }
            if !fsutil::is_writable(directory) {
                message::warning(
                    parent,
                    tr("Output folder is not writable"),
                    tr("You do not have permission to write to the selected output folder."),
                    None,
                )
                .await;
                return false;
            }
        }

        let Some(files) = self.collect_files(&options).await else {
            return false;
        };

        let formats = plan::required_writable_formats(&options, &files);
        self.set_waiting(true);
        let unavailable: Vec<String> =
            gio::spawn_blocking(move || magick::unwritable_formats(&formats)).await.unwrap_or_default();
        self.set_waiting(false);
        if !unavailable.is_empty() {
            message::warning(
                parent,
                tr("Output format unavailable"),
                &fill(
                    tr("ImageMagick cannot write the following output format(s) on this system:\n\n%1\n\nInstall the required encoder/delegate or choose a different output format."),
                    &[&unavailable.join(", ")],
                ),
                None,
            )
            .await;
            return false;
        }

        // Thousands of files mean tens of thousands of file-system calls:
        // keep them off the main loop so the window stays responsive.
        self.set_waiting(true);
        let analysis = {
            let (options, files) = (options.clone(), files.clone());
            gio::spawn_blocking(move || plan::analyze_outputs(&options, &files)).await
        };
        self.set_waiting(false);
        let Ok(analysis) = analysis else {
            return false;
        };

        if !analysis.dangling_symlinks.is_empty() {
            let list: Vec<String> =
                analysis.dangling_symlinks.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            message::warning(
                parent,
                tr("Dangling output symbolic link"),
                &fill(
                    tr("An output path is a symbolic link whose target does not exist:\n\n%1\n\nChoose a different filename or output folder before continuing."),
                    &[&list_preview(&list)],
                ),
                None,
            )
            .await;
            return false;
        }
        if !analysis.duplicate_names.is_empty() {
            message::warning(
                parent,
                tr("Duplicate output names"),
                &fill(
                    tr("Two or more selected images would create the same output filename:\n\n%1\n\nChange the filename suffix or choose a different output folder."),
                    &[&list_preview(&analysis.duplicate_names)],
                ),
                None,
            )
            .await;
            return false;
        }
        if !analysis.conflicting_sources.is_empty() {
            message::warning(
                parent,
                tr("Output conflicts with selected source"),
                &fill(
                    tr("An output path would replace another selected source image:\n\n%1\n\nChange the filename suffix or output folder."),
                    &[&list_preview(&analysis.conflicting_sources)],
                ),
                None,
            )
            .await;
            return false;
        }
        if !analysis.hard_linked.is_empty()
            && !message::confirm(
                parent,
                tr("Hard-linked output files"),
                &trn(
                    "%n output file has multiple hard links. Atomic replacement changes only the selected path; other hard links will keep the previous file content.\n\nContinue?",
                    "%n output files have multiple hard links. Atomic replacement changes only the selected paths; other hard links will keep the previous file content.\n\nContinue?",
                    analysis.hard_linked.len() as u64,
                ),
            )
            .await
        {
            return false;
        }
        if analysis.source_overwrites > 0
            && !message::confirm(
                parent,
                tr("Overwrite source images?"),
                &trn(
                    "%n source image will be overwritten. This cannot be undone by this application.",
                    "%n source images will be overwritten. This cannot be undone by this application.",
                    analysis.source_overwrites as u64,
                ),
            )
            .await
        {
            return false;
        }
        if analysis.existing_outputs > 0
            && !message::confirm(
                parent,
                tr("Existing output files"),
                &trn(
                    "%n output file already exists and will be replaced.",
                    "%n output files already exist and will be replaced.",
                    analysis.existing_outputs as u64,
                ),
            )
            .await
        {
            return false;
        }

        // Only settings from a batch that passed validation and the
        // confirmations are remembered.
        self.save_settings();

        let operation = match self.mode {
            Mode::Resize => tr("Resizing images..."),
            Mode::RotateLeft | Mode::RotateRight => tr("Rotating images..."),
            Mode::Convert => tr("Converting images..."),
        };

        self.set_waiting(true);
        let job_options = options.clone();
        let total = files.len();
        let jobs = gio::spawn_blocking(move || -> Result<Vec<plan::Job>, String> {
            // Subfolders recreated below a custom output folder.
            if custom_output && !job_options.source_roots.is_empty() {
                let directories: HashSet<PathBuf> = files
                    .iter()
                    .filter_map(|input| job_options.output_path(input).parent().map(Path::to_path_buf))
                    .collect();
                for directory in directories {
                    std::fs::create_dir_all(&directory).map_err(|error| {
                        fill(tr("%1: %2"), &[&directory.to_string_lossy(), &fsutil::strerror(&error)])
                    })?;
                }
            }
            let jpegtran = if job_options.mode.is_rotation() { magick::jpegtran() } else { None };
            let jobs = plan::build_jobs(&job_options, &files, &magick_program, jpegtran.as_deref());
            let directories: Vec<PathBuf> =
                jobs.iter().filter_map(|job| job.temporary_output.parent().map(Path::to_path_buf)).collect();
            magick::cleanup_stale_temporary_outputs(&fsutil::dedup_preserving_order(&directories));
            Ok(jobs)
        })
        .await;
        self.set_waiting(false);
        let jobs = match jobs {
            Ok(Ok(jobs)) => jobs,
            Ok(Err(error)) => {
                message::error(Some(parent), tr("Could not create output folder"), &error).await;
                return false;
            }
            Err(_) => return false,
        };
        let summary = progress::run(parent, jobs, options.parallel_jobs, operation).await;
        self.report(&summary, total).await
    }

    /// The images to process: individually selected files plus the images
    /// found in selected folders (after a confirmation showing the count).
    /// None when there is nothing to do or the user declined.
    async fn collect_files(&self, options: &Options) -> Option<Vec<PathBuf>> {
        if self.folders.is_empty() {
            return Some(self.files.clone());
        }
        let parent: &gtk::Window = self.window.upcast_ref();
        let recursive = self.include_subfolders.as_ref().is_some_and(|c| c.is_active());
        // Earlier results inside the scanned tree must not become inputs.
        let exclude: Vec<PathBuf> = if options.mode.has_output_folder() && !options.same_output_folder {
            options.output_directory.iter().cloned().collect()
        } else {
            Vec::new()
        };

        self.set_waiting(true);
        let (folders, selected, scan_options) = (self.folders.clone(), self.files.clone(), options.clone());
        let scanned = gio::spawn_blocking(move || {
            let result = scan::collect_images(&folders, recursive, &exclude);
            let found: HashSet<PathBuf> = result.files.iter().cloned().collect();
            let mut files = selected;
            files.extend(result.files);
            let files = fsutil::dedup_preserving_order(&files);
            let (files, skipped) = plan::without_previous_outputs(&scan_options, files, &found);
            (files, skipped, result.unreadable.len())
        })
        .await;
        self.set_waiting(false);
        let (files, skipped, unreadable) = scanned.ok()?;

        if files.is_empty() {
            message::warning(
                parent,
                tr("No images found"),
                tr("The selected folders contain no supported images."),
                None,
            )
            .await;
            return None;
        }

        let mut text = vec![trn("Found %n image.", "Found %n images.", files.len() as u64)];
        if skipped > 0 {
            text.push(trn(
                "%n file was skipped because it is the output of another image in this batch.",
                "%n files were skipped because they are the output of other images in this batch.",
                skipped as u64,
            ));
        }
        if unreadable > 0 {
            text.push(trn(
                "%n folder could not be read and was skipped.",
                "%n folders could not be read and were skipped.",
                unreadable as u64,
            ));
        }
        message::ask(parent, tr("Process images in folder?"), &text.join("\n\n"), tr("Process")).await.then_some(files)
    }

    async fn report(&self, summary: &Summary, total: usize) -> bool {
        let parent: &gtk::Window = self.window.upcast_ref();
        let details = combined_details(summary);

        if summary.canceled {
            let not_processed = total.saturating_sub(summary.succeeded + summary.failed);
            let text = fill(
                tr("Processing was canceled.\n\nSuccessful: %1\nFailed: %2\nCanceled or not processed: %3"),
                &[&summary.succeeded, &summary.failed, &not_processed],
            );
            let details = (!summary.errors.is_empty() || !summary.warnings.is_empty()).then_some(details.as_str());
            message::information(parent, tr("Canceled"), &text, details).await;
            return false;
        }

        let processed =
            trn("Processed %n image successfully.", "Processed %n images successfully.", summary.succeeded as u64);
        if summary.failed == 0 && summary.warnings.is_empty() {
            message::information(parent, tr("Done"), &processed, None).await;
            return true;
        }
        if summary.failed == 0 {
            let reported = trn("%n warning was reported.", "%n warnings were reported.", summary.warnings.len() as u64);
            message::warning(
                parent,
                tr("Completed with warnings"),
                &format!("{processed}\n{reported}"),
                Some(&details),
            )
            .await;
            return true;
        }

        let text = fill(
            tr("Successful: %1\nFailed: %2\nWarnings: %3"),
            &[&summary.succeeded, &summary.failed, &summary.warnings.len()],
        );
        message::warning(parent, tr("Completed with errors"), &text, Some(&details)).await;
        false
    }
}

fn combined_details(summary: &Summary) -> String {
    let mut sections = Vec::new();
    if !summary.errors.is_empty() {
        sections.push(fill(tr("Errors:\n%1"), &[&summary.errors.join("\n\n")]));
    }
    if !summary.warnings.is_empty() {
        sections.push(fill(tr("Warnings:\n%1"), &[&summary.warnings.join("\n\n")]));
    }
    let details = sections.join("\n\n");
    if details.chars().count() > DETAILS_LIMIT {
        let mut truncated: String = details.chars().take(DETAILS_LIMIT).collect();
        truncated.push_str(tr("\n\n[additional details omitted]"));
        truncated
    } else {
        details
    }
}
