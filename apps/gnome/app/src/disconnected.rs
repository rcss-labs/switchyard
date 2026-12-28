//! Shown instead of every screen while Core is unreachable (design 12.5: disconnected state).

use crate::util::*;
use adw::prelude::*;
use app_core::state::{AppState, Connection};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

const START_CORE_ARGV: [&str; 4] = ["systemctl", "--user", "start", "switchyard-core.service"];

pub struct DisconnectedView {
    pub root: adw::StatusPage,
    start: gtk::Button,
    spinner: gtk::Spinner,
    result: gtk::Label,
    starting: Cell<bool>,
    socket_path: PathBuf,
}

impl DisconnectedView {
    pub fn new(socket_path: PathBuf) -> Rc<DisconnectedView> {
        let root = adw::StatusPage::new();
        root.set_icon_name(Some("com.rcsslabs.switchyard"));
        root.set_title("Switchyard Core is not running");

        let column = gtk::Box::new(gtk::Orientation::Vertical, 12);
        column.set_halign(gtk::Align::Center);
        let start = pill_button("Start Switchyard Core", true);
        start.set_halign(gtk::Align::Center);
        start.set_tooltip_text(Some("Runs: systemctl --user start switchyard-core.service"));
        let spinner = gtk::Spinner::new();
        let result = gtk::Label::new(None);
        result.set_wrap(true);
        result.set_max_width_chars(60);
        result.set_justify(gtk::Justification::Center);
        let retry = dim_label("This window reconnects on its own as soon as Core is up.");
        retry.add_css_class("caption");
        column.append(&start);
        column.append(&spinner);
        column.append(&result);
        column.append(&retry);
        root.set_child(Some(&column));

        let view = Rc::new(DisconnectedView {
            root,
            start,
            spinner,
            result,
            starting: Cell::new(false),
            socket_path,
        });
        let weak = Rc::downgrade(&view);
        view.start.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.start_core();
            }
        });
        view
    }

    pub fn start_core(self: &Rc<Self>) {
        if self.starting.replace(true) {
            return;
        }
        self.start.set_sensitive(false);
        self.spinner.set_spinning(true);
        self.result.set_text("Starting Switchyard Core...");
        self.result.remove_css_class("error");
        let view = self.clone();
        run_argv(&START_CORE_ARGV, move |outcome| {
            view.starting.set(false);
            view.start.set_sensitive(true);
            view.spinner.set_spinning(false);
            match outcome {
                Ok(()) => view.result.set_text("Core was started. Connecting..."),
                Err(message) => {
                    view.result.add_css_class("error");
                    view.result
                        .set_text(&format!("Could not start Core: {message}"));
                }
            }
        });
    }

    pub fn refresh(&self, state: &AppState) {
        let reason = match &state.connection {
            Connection::Disconnected { error } => error.clone(),
            _ => String::new(),
        };
        let path = self.socket_path.display().to_string();
        // The error often names the socket already; do not say it twice.
        let socket_line = if reason.contains(&path) {
            String::new()
        } else {
            format!("\nSocket: {path}")
        };
        self.root
            .set_description(Some(&gtk::glib::markup_escape_text(&format!(
                "Agents, the inbox and settings come from Core. {reason}{socket_line}"
            ))));
    }
}
