//! The number on the app's icon: how many agents wait for the owner. Ubuntu's dock and Dash to Dock
//! read it from this signal; a desktop without a dock ignores it.

use adw::prelude::*;
use gtk::{gio, glib};
use std::collections::HashMap;

const DESKTOP_FILE: &str = "application://com.rcsslabs.switchyard.desktop";

/// `(sa{sv})`: whose icon, and what to change on it.
fn message(waiting: usize) -> glib::Variant {
    let changes = HashMap::from([
        ("count", (waiting as i64).to_variant()),
        ("count-visible", (waiting > 0).to_variant()),
    ]);
    (DESKTOP_FILE, changes).to_variant()
}

pub fn show(app: &impl IsA<gio::Application>, waiting: usize) {
    let Some(bus) = app.dbus_connection() else {
        return;
    };
    let _ = bus.emit_signal(
        None,
        "/com/rcsslabs/switchyard/icon",
        "com.canonical.Unity.LauncherEntry",
        "Update",
        Some(&message(waiting)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_is_shown_while_somebody_waits_and_hidden_otherwise() {
        for (waiting, visible) in [(3, true), (0, false)] {
            let message = message(waiting);
            assert_eq!(message.type_().as_str(), "(sa{sv})");
            assert_eq!(message.child_value(0).str(), Some(DESKTOP_FILE));
            let changes = glib::VariantDict::new(Some(&message.child_value(1)));
            assert_eq!(
                changes.lookup::<i64>("count").unwrap(),
                Some(waiting as i64)
            );
            assert_eq!(
                changes.lookup::<bool>("count-visible").unwrap(),
                Some(visible)
            );
        }
    }
}
