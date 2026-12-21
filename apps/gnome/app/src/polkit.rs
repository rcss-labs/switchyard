//! Admin unlock through polkit (design 12.4): the action `com.rcsslabs.switchyard.admin-unlock` is
//! `auth_self`, so the person confirms with their own password before `admin.unlock` is called.
//! The check fails closed: if polkit is missing or answers no, nothing is unlocked.

use adw::prelude::*;
use app_core::controller::AdminGate;
use gtk::gio;
use gtk::glib;
use std::collections::HashMap;

pub const ACTION_ID: &str = "com.rcsslabs.switchyard.admin-unlock";
const AUTHORITY: &str = "org.freedesktop.PolicyKit1";
const ALLOW_USER_INTERACTION: u32 = 1;

pub struct PolkitGate;

impl AdminGate for PolkitGate {
    fn authenticate(&self, done: Box<dyn FnOnce(Result<(), String>) + Send>) {
        // Called from the connection thread: hop onto the GTK main loop for the D-Bus call.
        glib::MainContext::default().invoke(move || {
            glib::spawn_future_local(async move {
                done(check_authorization().await);
            });
        });
    }
}

async fn check_authorization() -> Result<(), String> {
    let connection = gio::bus_get_future(gio::BusType::System)
        .await
        .map_err(|_| {
            "Admin unlock needs polkit, and the system bus is not reachable.".to_string()
        })?;
    let name = connection
        .unique_name()
        .ok_or_else(|| "No D-Bus name for this application.".to_string())?
        .to_string();
    let subject_details: HashMap<String, glib::Variant> =
        HashMap::from([("name".to_string(), name.to_variant())]);
    let subject = ("system-bus-name", subject_details);
    let details: HashMap<String, String> = HashMap::from([(
        "polkit.message".to_string(),
        "Switchyard needs your confirmation to change admin settings.".to_string(),
    )]);
    let parameters = (subject, ACTION_ID, details, ALLOW_USER_INTERACTION, "").to_variant();
    let reply = connection
        .call_future(
            Some(AUTHORITY),
            "/org/freedesktop/PolicyKit1/Authority",
            "org.freedesktop.PolicyKit1.Authority",
            "CheckAuthorization",
            Some(&parameters),
            Some(glib::VariantTy::new("((bba{ss}))").map_err(|e| e.to_string())?),
            gio::DBusCallFlags::NONE,
            300_000, // the person needs time to type a password
        )
        .await
        .map_err(|e| {
            if e.matches(gio::DBusError::ServiceUnknown) {
                "Admin unlock needs polkit, which is not running on this system.".to_string()
            } else {
                format!("Admin unlock failed: {}", e.message())
            }
        })?;
    let result = reply.child_value(0);
    let authorized = result.child_value(0).get::<bool>().unwrap_or(false);
    if authorized {
        Ok(())
    } else {
        let dismissed = result
            .child_value(2)
            .get::<HashMap<String, String>>()
            .and_then(|m| m.get("polkit.dismissed").cloned());
        Err(if dismissed.is_some() {
            "Admin unlock was cancelled.".to_string()
        } else {
            "Admin unlock was not authorized.".to_string()
        })
    }
}
