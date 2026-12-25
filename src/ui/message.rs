// SPDX-License-Identifier: GPL-3.0-or-later
//! Modal message boxes with an optional expandable "Details" section
//! (the GTK counterpart of `QMessageBox` with detailed text).

use gtk::glib;
use gtk::prelude::*;

use crate::i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Information,
    Warning,
    Error,
    Question,
}

impl Kind {
    fn icon_name(self) -> &'static str {
        match self {
            Kind::Information => "dialog-information",
            Kind::Warning => "dialog-warning",
            Kind::Error => "dialog-error",
            Kind::Question => "dialog-question",
        }
    }
}

/// The buttons of a message box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buttons {
    /// A single OK button.
    Acknowledge,
    /// Cancel (default) and a destructive-styled OK: for overwrites.
    ConfirmRisky,
    /// Cancel and a suggested-styled default button with this label: for
    /// questions where continuing is the expected answer.
    Proceed(&'static str),
}

/// Shows a message and waits until it is dismissed. Returns `true` for the
/// OK/proceed button; closing the window or Escape counts as Cancel.
pub async fn show(
    parent: Option<&gtk::Window>,
    kind: Kind,
    title: &str,
    text: &str,
    details: Option<&str>,
    choice: Buttons,
) -> bool {
    let confirm = choice != Buttons::Acknowledge;
    let (sender, receiver) = async_channel::bounded::<bool>(1);

    let window = gtk::Window::builder()
        .title(title)
        .modal(true)
        .resizable(details.is_some())
        .default_width(460)
        .icon_name(kind.icon_name())
        .build();
    if let Some(parent) = parent {
        window.set_transient_for(Some(parent));
        window.set_destroy_with_parent(true);
    }

    let outer = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();

    let top = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    let icon = gtk::Image::from_icon_name(kind.icon_name());
    icon.set_pixel_size(48);
    icon.set_valign(gtk::Align::Start);
    top.append(&icon);

    let texts = gtk::Box::new(gtk::Orientation::Vertical, 6);
    texts.set_hexpand(true);
    let heading = gtk::Label::new(None);
    heading.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(title)));
    heading.set_xalign(0.0);
    heading.set_wrap(true);
    texts.append(&heading);

    let body = gtk::Label::new(Some(text));
    body.set_xalign(0.0);
    body.set_wrap(true);
    body.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    body.set_max_width_chars(64);
    body.set_selectable(true);
    texts.append(&body);
    top.append(&texts);
    outer.append(&top);

    if let Some(details) = details {
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_text(details);
        let view = gtk::TextView::builder()
            .buffer(&buffer)
            .editable(false)
            .cursor_visible(false)
            .monospace(true)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(6)
            .bottom_margin(6)
            .left_margin(6)
            .right_margin(6)
            .build();
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&view)
            .min_content_height(180)
            .max_content_height(360)
            .propagate_natural_height(true)
            .hexpand(true)
            .vexpand(true)
            .build();
        scrolled.add_css_class("frame");
        let expander = gtk::Expander::builder().label(tr("Details")).child(&scrolled).build();
        outer.append(&expander);
    }

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let ok = gtk::Button::with_label(match choice {
        Buttons::Proceed(label) => label,
        _ => tr("OK"),
    });
    let default_button = if confirm {
        let cancel = gtk::Button::with_label(tr("Cancel"));
        buttons.append(&cancel);
        let sender = sender.clone();
        let window = window.downgrade();
        cancel.connect_clicked(move |_| {
            let _ = sender.try_send(false);
            if let Some(window) = window.upgrade() {
                window.close();
            }
        });
        if let Buttons::Proceed(_) = choice {
            ok.add_css_class("suggested-action");
            ok.clone()
        } else {
            ok.add_css_class("destructive-action");
            cancel
        }
    } else {
        ok.add_css_class("suggested-action");
        ok.clone()
    };
    buttons.append(&ok);
    outer.append(&buttons);

    {
        let sender = sender.clone();
        let window = window.downgrade();
        ok.connect_clicked(move |_| {
            let _ = sender.try_send(true);
            if let Some(window) = window.upgrade() {
                window.close();
            }
        });
    }
    {
        // Closing the window counts as Cancel for confirmations.
        let sender = sender.clone();
        window.connect_close_request(move |_| {
            let _ = sender.try_send(!confirm);
            glib::Propagation::Proceed
        });
    }
    close_on_escape(&window);

    window.set_child(Some(&outer));
    window.set_default_widget(Some(&default_button));
    {
        // GTK picks the first focusable widget (the selectable text, fully
        // selected) when the window maps; focus the default button instead.
        let default_button = default_button.clone();
        let body = body.clone();
        window.connect_map(move |_| {
            default_button.grab_focus();
            body.select_region(0, 0);
        });
    }
    window.present();

    let result = receiver.recv().await.unwrap_or(!confirm);
    window.destroy();
    result
}

pub fn close_on_escape(window: &gtk::Window) {
    let controller = gtk::EventControllerKey::new();
    let weak = window.downgrade();
    controller.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            if let Some(window) = weak.upgrade() {
                window.close();
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(controller);
}

pub async fn information(parent: &gtk::Window, title: &str, text: &str, details: Option<&str>) {
    show(Some(parent), Kind::Information, title, text, details, Buttons::Acknowledge).await;
}

pub async fn warning(parent: &gtk::Window, title: &str, text: &str, details: Option<&str>) {
    show(Some(parent), Kind::Warning, title, text, details, Buttons::Acknowledge).await;
}

pub async fn error(parent: Option<&gtk::Window>, title: &str, text: &str) {
    show(parent, Kind::Error, title, text, None, Buttons::Acknowledge).await;
}

/// Warning with Cancel (default) and OK; `true` means continue.
pub async fn confirm(parent: &gtk::Window, title: &str, text: &str) -> bool {
    show(Some(parent), Kind::Warning, title, text, None, Buttons::ConfirmRisky).await
}

/// Question with Cancel and `proceed` (default); `true` means continue.
pub async fn ask(parent: &gtk::Window, title: &str, text: &str, proceed: &'static str) -> bool {
    show(Some(parent), Kind::Question, title, text, None, Buttons::Proceed(proceed)).await
}
