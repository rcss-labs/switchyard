//! The row above the Inbox about meetings and held notifications. The words are in
//! `app_core::calendar`. It chooses itself again as time passes: Core sends no event for that.

use crate::connectors::plain;
use crate::ctx::{on_main, Ctx, SettingsPage, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::calendar::{row_text, Row, RowButton, HOLD_MINUTES};
use app_core::state::AppState;
use app_core::RpcResult;
use std::cell::RefCell;
use std::rc::Rc;

/// Often enough that the row is never half a minute late.
const EVERY_SECONDS: u32 = 15;

pub struct HoldRow {
    ctx: Rc<Ctx>,
    pub root: gtk::Box,
    words: gtk::Label,
    button: gtk::Button,
    shown: RefCell<Option<Row>>,
}

/// Starts a hold of an hour, or ends the one that is on.
pub fn hold(ctx: &Rc<Ctx>, release: bool) {
    let (controller, after) = (ctx.controller.clone(), ctx.clone());
    on_main(
        move |done| match release {
            true => controller.hold_release(done),
            false => controller.hold_start(HOLD_MINUTES, done),
        },
        move |result: RpcResult<()>| after.handle(result, |()| {}),
    );
}

impl HoldRow {
    pub fn new(ctx: Rc<Ctx>) -> Rc<HoldRow> {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        line.set_margin_top(8);
        line.set_margin_bottom(8);
        line.set_margin_start(12);
        line.set_margin_end(12);
        let words = plain("");
        words.set_hexpand(true);
        words.set_widget_name("sy-hold-words");
        let button = gtk::Button::new();
        button.set_valign(gtk::Align::Center);
        button.set_widget_name("sy-hold-button");
        line.append(&words);
        line.append(&button);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_widget_name("sy-hold-row");
        root.append(&line);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        crate::aws_card::wraps_like_a_column(&root);
        root.set_visible(false);
        let row = Rc::new(HoldRow {
            ctx,
            root,
            words,
            button,
            shown: RefCell::default(),
        });

        let weak = Rc::downgrade(&row);
        row.button.connect_clicked(move |_| {
            let Some(row) = weak.upgrade() else { return };
            let what = row.shown.borrow().as_ref().and_then(|r| r.button.clone());
            match what {
                Some(RowButton::Release) => hold(&row.ctx, true),
                Some(RowButton::Settings) => row
                    .ctx
                    .command(UiCommand::OpenSettings(SettingsPage::Sources)),
                Some(RowButton::Join(url)) => open_uri(&url),
                None => {}
            }
        });
        let weak = Rc::downgrade(&row);
        gtk::glib::timeout_add_seconds_local(EVERY_SECONDS, move || {
            let Some(row) = weak.upgrade() else {
                return gtk::glib::ControlFlow::Break;
            };
            row.refresh(&row.ctx.controller.snapshot());
            gtk::glib::ControlFlow::Continue
        });
        row
    }

    pub fn refresh(&self, state: &AppState) {
        self.refresh_at(state, &chrono::Local::now());
    }

    /// What the row is at this time.
    pub fn refresh_at(&self, state: &AppState, clock: &chrono::DateTime<chrono::Local>) {
        let kept = &state.calendar;
        let next = row_text(kept.now.as_ref(), kept.hold.as_ref(), clock);
        if *self.shown.borrow() == next {
            return;
        }
        if let Some(row) = &next {
            // A meeting's title is a stranger's: the label reads no markup.
            self.words.set_text(&row.text);
            let button = row.button.as_ref();
            self.button.set_visible(button.is_some());
            self.button.set_label(button.map_or("", RowButton::label));
        }
        self.root.set_visible(next.is_some());
        *self.shown.borrow_mut() = next;
    }
}
