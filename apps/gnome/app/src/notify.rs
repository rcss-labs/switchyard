//! Native notifications (design 13): waiting for you, finished, failed, a credential that cannot be read. Every
//! notification is withdrawn after about five seconds so it never sits on top of the controls; the
//! sidebar and the tray keep the count.

use adw::prelude::*;
use app_core::connectors::Service;
use app_core::state::Notice;
use gtk::{gio, glib};
use switchyard_proto::NoticeKind;

const DISMISS_AFTER_SECONDS: u32 = 5;

/// The body as the server reads it.
fn body_for(body: &str, reads_markup: bool) -> String {
    if reads_markup {
        glib::markup_escape_text(body).to_string()
    } else {
        body.to_string()
    }
}

/// GLib hands notifications to GNOME Shell's own interface when it is there, which shows the body
/// as it is, and else to the freedesktop one, whose servers may read markup in it.
fn reads_markup(app: &gio::Application) -> bool {
    let Some(bus) = app.dbus_connection() else {
        return false;
    };
    let shells_own = bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&("org.gtk.Notifications",).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    );
    !shells_own
        .ok()
        .and_then(|reply| reply.get::<(bool,)>())
        .is_some_and(|(there,)| there)
}

pub fn show(
    app: &impl IsA<gio::Application>,
    notice: &Notice,
    connector: Option<Service>,
    counter: u64,
) {
    let notification = gio::Notification::new(&notice.title);
    let markup = reads_markup(app.upcast_ref());
    notification.set_body(Some(&body_for(&notice.body, markup)));
    notification.set_icon(&gio::ThemedIcon::new("com.rcsslabs.switchyard"));
    let id = format!("notice-{counter}");
    if notice.kind == NoticeKind::UpdateAvailable {
        // Nothing to open but the window: its banner offers the update.
        notification.set_default_action("app.show-window");
    } else if let Some(service) = connector {
        let target = service.name().to_variant();
        notification.set_default_action_and_target_value("app.open-connector", Some(&target));
    } else if let Some(session) = &notice.session_id {
        // The agent opens at its terminal, where it is answered or read.
        let target = session.to_variant();
        notification.set_default_action_and_target_value("app.open-agent", Some(&target));
    }
    app.send_notification(Some(&id), &notification);
    let app = app.clone().upcast::<gio::Application>();
    glib::timeout_add_seconds_local_once(DISMISS_AFTER_SECONDS, move || {
        app.withdraw_notification(&id);
    });
}

#[cfg(test)]
mod tests {
    use super::body_for;

    #[test]
    fn a_body_is_escaped_for_a_server_that_reads_markup() {
        let body = "run <b>this</b> & that_one";
        assert_eq!(
            body_for(body, true),
            "run &lt;b&gt;this&lt;/b&gt; &amp; that_one"
        );
        assert_eq!(body_for(body, false), body, "GNOME shows it as it is");
    }
}
