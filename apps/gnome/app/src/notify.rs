//! Native notifications (design 13): plan ready, approval needed, finished, failed, credentials and SSO.
//! Approval notifications carry Allow once / Deny buttons. Every notification is withdrawn after about
//! five seconds so it never sits on top of the controls; the sidebar and the tray keep the count.

use adw::prelude::*;
use app_core::state::Notice;
use gtk::{gio, glib};
use switchyard_proto::NoticeKind;

const DISMISS_AFTER_SECONDS: u32 = 5;

fn tab_for(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::PlanReady => "plan",
        NoticeKind::ApprovalNeeded => "approvals",
        NoticeKind::AgentFinished | NoticeKind::AgentFailed => "terminal",
        NoticeKind::CredentialsExpiring | NoticeKind::SsoLoginNeeded => "info",
        NoticeKind::UpdateAvailable => "info",
    }
}

pub fn show(app: &impl IsA<gio::Application>, notice: &Notice, counter: u64) {
    let notification = gio::Notification::new(&notice.title);
    notification.set_body(Some(&notice.body));
    notification.set_icon(&gio::ThemedIcon::new("com.rcsslabs.switchyard"));
    let id = match &notice.approval_id {
        Some(approval) => format!("approval-{approval}"),
        None => format!("notice-{counter}"),
    };
    if notice.kind == NoticeKind::UpdateAvailable {
        // Nothing to open but the window: its banner offers the update.
        notification.set_default_action("app.show-window");
    } else if let Some(session) = &notice.session_id {
        let target = (session.as_str(), tab_for(notice.kind)).to_variant();
        notification.set_default_action_and_target_value("app.open-agent", Some(&target));
    }
    if let Some(approval) = &notice.approval_id {
        notification.set_priority(gio::NotificationPriority::High);
        let allow = (approval.as_str(), "once").to_variant();
        let deny = (approval.as_str(), "deny").to_variant();
        // An approval that can only be allowed for the whole folder is answered in the app.
        if notice.allows_once {
            notification.add_button_with_target_value(
                "Allow once",
                "app.decide-approval",
                Some(&allow),
            );
        }
        notification.add_button_with_target_value("Deny", "app.decide-approval", Some(&deny));
    }
    app.send_notification(Some(&id), &notification);
    let app = app.clone().upcast::<gio::Application>();
    glib::timeout_add_seconds_local_once(DISMISS_AFTER_SECONDS, move || {
        app.withdraw_notification(&id);
    });
}
