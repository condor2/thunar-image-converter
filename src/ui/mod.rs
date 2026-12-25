// SPDX-License-Identifier: GPL-3.0-or-later
//! GTK 4 user interface.

mod dialog;
mod message;
mod progress;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

use crate::cli::Inputs;
use crate::i18n::tr;
use crate::plan::Mode;

fn init() -> bool {
    glib::set_prgname(Some(crate::APP_NAME));
    glib::set_application_name(tr("Thunar Image Converter"));
    match gtk::init() {
        Ok(()) => true,
        Err(err) => {
            eprintln!("{}: {err}", crate::APP_NAME);
            false
        }
    }
}

fn application() -> gtk::Application {
    // NON_UNIQUE: several Thunar actions may run at the same time; each
    // invocation is its own process with its own dialog.
    gtk::Application::builder().application_id(crate::APP_ID).flags(gio::ApplicationFlags::NON_UNIQUE).build()
}

/// Shows the options dialog. Returns 0 when a batch completed and the
/// dialog was accepted, 1 when it was canceled or closed.
pub fn run_dialog(mode: Mode, inputs: Inputs) -> i32 {
    if !init() {
        return 1;
    }
    let app = application();
    let exit_code = Rc::new(Cell::new(1));
    let inputs = Rc::new(inputs);
    // Signal handlers only hold weak references; this keeps the dialog
    // state alive for the lifetime of the main loop.
    let holder: Rc<RefCell<Option<Rc<dialog::Dialog>>>> = Rc::default();
    {
        let exit_code = Rc::clone(&exit_code);
        let holder = Rc::clone(&holder);
        app.connect_activate(move |app| {
            let dialog =
                dialog::Dialog::build(app, mode, inputs.files.clone(), inputs.folders.clone(), Rc::clone(&exit_code));
            holder.replace(Some(dialog));
        });
    }
    app.run_with_args::<&str>(&[]);
    holder.replace(None);
    exit_code.get()
}

/// Reports a startup problem graphically (and on stderr); returns 2.
pub fn run_error(title: &str, text: &str) -> i32 {
    eprintln!("{title}: {text}");
    if !init() {
        return 2;
    }
    let app = application();
    let (title, text) = (title.to_owned(), text.to_owned());
    app.connect_activate(move |app| {
        let guard = app.hold();
        let (title, text) = (title.clone(), text.clone());
        glib::spawn_future_local(async move {
            message::error(None, &title, &text).await;
            drop(guard);
        });
    });
    app.run_with_args::<&str>(&[]);
    2
}
