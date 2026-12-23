//! Native notifications (design 13): waiting for you, finished, failed, a credential that cannot be read. Every
//! notification is withdrawn after about five seconds so it never sits on top of the controls; the
//! sidebar and the tray keep the count.

use adw::prelude::*;
use app_core::connectors::Service;
use app_core::state::Notice;
use gtk::{gio, glib};
use switchyard_proto::NoticeKind;

const DISMISS_AFTER_SECONDS: u32 = 5;

pub fn show(
    app: &impl IsA<gio::Application>,
    notice: &Notice,
    connector: Option<Service>,
    counter: u64,
) {
    let notification = gio::Notification::new(&notice.title);
    notification.set_body(Some(&notice.body));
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
