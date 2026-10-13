// SPDX-License-Identifier: GPL-3.0-or-later
//! Modal progress window driving a [`Batch`].
//!
//! The window stays visible and modal until every worker has stopped, also
//! after Cancel, Escape or the window-manager close button, so the summary
//! can never race with a late worker.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

use crate::i18n::{fill, tr};
use crate::plan::Job;
use crate::runner::{Batch, Event, Summary};

const KILL_GRACE: Duration = Duration::from_millis(1500);

struct ProgressWindow {
    window: gtk::Window,
    label: gtk::Label,
    bar: gtk::ProgressBar,
    cancel: gtk::Button,
}

impl ProgressWindow {
    fn new(parent: &gtk::Window) -> ProgressWindow {
        let window = gtk::Window::builder()
            .title(tr("Thunar Image Converter"))
            .modal(true)
            .resizable(false)
            .default_width(400)
            .transient_for(parent)
            .destroy_with_parent(true)
            .build();

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(18)
            .margin_end(18)
            .build();
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_wrap(true);
        let bar = gtk::ProgressBar::new();
        let cancel = gtk::Button::with_label(tr("Cancel"));
        cancel.set_halign(gtk::Align::End);
        content.append(&label);
        content.append(&bar);
        content.append(&cancel);
        window.set_child(Some(&content));

        ProgressWindow { window, label, bar, cancel }
    }

    fn update(&self, operation: &str, completed: usize, total: usize, running: usize) {
        self.label.set_text(&fill(
            tr("%1\nCompleted %2 of %3\nRunning jobs: %4"),
            &[&operation, &completed, &total, &running],
        ));
        let fraction = if total == 0 { 1.0 } else { completed as f64 / total as f64 };
        self.bar.set_fraction(fraction.clamp(0.0, 1.0));
    }

    fn show_canceling(&self) {
        self.label.set_text(tr("Canceling running jobs..."));
        self.cancel.set_sensitive(false);
        self.window.present();
    }
}

/// Runs the batch with a modal progress window and returns its summary.
pub async fn run(parent: &gtk::Window, jobs: Vec<Job>, max_workers: usize, operation: &str) -> Summary {
    let total = jobs.len();
    let (sender, receiver) = async_channel::unbounded();
    let batch = Rc::new(Batch::start(jobs, max_workers, sender));
    let ui = Rc::new(ProgressWindow::new(parent));
    let canceled = Rc::new(Cell::new(false));

    let request_cancel: Rc<dyn Fn()> = {
        let batch = Rc::clone(&batch);
        let ui = Rc::downgrade(&ui);
        let canceled = Rc::clone(&canceled);
        Rc::new(move || {
            if let Some(ui) = ui.upgrade() {
                ui.show_canceling();
            }
            if canceled.replace(true) {
                return;
            }
            batch.cancel();
            let batch = Rc::clone(&batch);
            glib::timeout_add_local_once(KILL_GRACE, move || batch.kill_remaining());
        })
    };

    {
        let request_cancel = Rc::clone(&request_cancel);
        ui.cancel.connect_clicked(move |_| request_cancel());
    }
    {
        let request_cancel = Rc::clone(&request_cancel);
        ui.window.connect_close_request(move |_| {
            request_cancel();
            glib::Propagation::Stop
        });
    }
    {
        let request_cancel = Rc::clone(&request_cancel);
        let controller = gtk::EventControllerKey::new();
        controller.connect_key_pressed(move |_, key, _, _| {
            if key == gtk::gdk::Key::Escape {
                request_cancel();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        ui.window.add_controller(controller);
    }

    ui.update(operation, 0, total, 0);
    ui.window.present();

    let mut summary = Summary::default();
    let mut running = 0usize;
    while let Ok(event) = receiver.recv().await {
        match event {
            Event::Started => running += 1,
            Event::Finished(outcome) => {
                running = running.saturating_sub(1);
                summary.record(outcome);
            }
        }
        if !canceled.get() {
            ui.update(operation, summary.completed(), total, running);
        }
    }

    summary.canceled = batch.is_canceled();
    batch.cleanup_all_temporary_outputs();
    ui.window.destroy();
    summary
}
