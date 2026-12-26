//! Settings, General, "Desktop search": what of this app the desktop's own search may show.

use crate::ctx::Ctx;
use crate::util::{dim_label, group as titled};
use adw::prelude::*;
use app_core::state::AppState;
use serde_json::{json, Value};
use std::cell::Cell;
use std::rc::Rc;
use switchyard_proto::{method, LauncherSettings, CAPABILITY_LAUNCHER};

/// A switch is stored at once, and only the key `launcher` with it: the rest of the page waits for
/// Save. Invisible for a Core without the search.
pub fn group(ctx: &Rc<Ctx>, state: &AppState) -> adw::PreferencesGroup {
    let group = titled("Desktop search", "");
    group.set_visible(state.has(CAPABILITY_LAUNCHER));
    let stored = state
        .settings
        .as_ref()
        .map(|s| s.launcher)
        .unwrap_or_default();
    let row = |title: &str, note: &str, name: &str| {
        let row = adw::SwitchRow::new();
        row.set_title(title);
        row.set_subtitle(note);
        row.set_widget_name(name);
        group.add(&row);
        row
    };
    let agents = row(
        "Find agents from the desktop's search",
        "Their names, ticket keys, projects and branches show as you type. A name can be a \
         ticket's title that somebody else wrote.",
        "sy-setting-search-agents",
    );
    let inbox = row(
        "Also Inbox items",
        "Titles of tickets and messages from other people.",
        "sy-setting-search-inbox",
    );
    let line = dim_label("Switch the whole search off in: Settings, Search");
    line.set_wrap(true);
    line.set_xalign(0.0);
    line.set_margin_top(8);
    group.add(&line);

    // Set while the switches are moved by the program, which saves nothing.
    let showing = Rc::new(Cell::new(false));
    let show: Rc<dyn Fn(LauncherSettings)> = Rc::new({
        let (agents, inbox, showing) = (agents.downgrade(), inbox.downgrade(), showing.clone());
        move |now: LauncherSettings| {
            let (Some(agents), Some(inbox)) = (agents.upgrade(), inbox.upgrade()) else {
                return;
            };
            showing.set(true);
            agents.set_active(now.agents);
            // With names off the search offers no Inbox items either.
            inbox.set_active(now.agents && now.inbox);
            inbox.set_sensitive(now.agents);
            showing.set(false);
        }
    });
    show(stored);

    // What Core is known to hold, for a switch it refuses to move.
    let kept = Rc::new(Cell::new(stored));
    // The newest of the saves on their way: only its answer moves the switches.
    let sent = Rc::new(Cell::new(0u32));
    for switch in [&agents, &inbox] {
        let (ctx, agents, inbox) = (ctx.clone(), agents.downgrade(), inbox.downgrade());
        let (showing, show, kept, sent) =
            (showing.clone(), show.clone(), kept.clone(), sent.clone());
        switch.connect_active_notify(move |_| {
            let (false, Some(agents), Some(inbox)) =
                (showing.get(), agents.upgrade(), inbox.upgrade())
            else {
                return;
            };
            let wanted = LauncherSettings {
                agents: agents.is_active(),
                inbox: agents.is_active() && inbox.is_active(),
            };
            show(wanted);
            let number = sent.get() + 1;
            sent.set(number);
            let (after, show, kept, sent) = (ctx.clone(), show.clone(), kept.clone(), sent.clone());
            ctx.call::<Value>(
                method::SETTINGS_SAVE,
                json!({"settings": {"launcher": wanted}}),
                move |answer| {
                    match answer {
                        Ok(_) => kept.set(wanted),
                        Err(e) => after.report(&e),
                    }
                    if sent.get() == number {
                        show(kept.get());
                    }
                },
            );
        });
    }
    group
}
