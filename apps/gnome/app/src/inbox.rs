//! Inbox (design 12.5 screen 1): items from Jira, GitHub and Slack with filters and "Send to agent".

use crate::ctx::{signature, Ctx, SettingsPage, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::RefreshResult;
use app_core::markdown::escape;
use app_core::state::{AppState, Area};
use app_core::viewmodel::*;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

pub struct InboxView {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    banner: adw::Banner,
    stack: gtk::Stack,
    list_holder: gtk::Box,
    empty: adw::StatusPage,
    refresh_button: gtk::Button,
    filter: RefCell<InboxFilter>,
    refresh_errors: RefCell<Vec<String>>,
    last_signature: Cell<u64>,
}

impl InboxView {
    pub fn new(ctx: Rc<Ctx>) -> Rc<InboxView> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let saved_filter = {
            let v = ctx.view.borrow();
            InboxFilter {
                source: [SourceKind::Jira, SourceKind::Github, SourceKind::Slack]
                    .into_iter()
                    .find(|k| Some(format!("{k:?}").to_lowercase()) == v.inbox_source),
                unseen_only: v.inbox_unseen_only,
                show_dismissed: v.inbox_show_dismissed,
            }
        };
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bar.set_margin_start(12);
        bar.set_margin_end(12);
        bar.set_margin_top(6);
        bar.set_margin_bottom(6);
        let sources = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        sources.add_css_class("linked");
        let mut group: Option<gtk::ToggleButton> = None;
        let mut buttons: Vec<(Option<SourceKind>, gtk::ToggleButton)> = vec![];
        for (kind, text) in [
            (None, "All"),
            (Some(SourceKind::Jira), "Jira"),
            (Some(SourceKind::Github), "GitHub"),
            (Some(SourceKind::Slack), "Slack"),
        ] {
            let button = gtk::ToggleButton::with_label(text);
            if let Some(first) = &group {
                button.set_group(Some(first));
            } else {
                group = Some(button.clone());
            }
            button.set_active(kind == saved_filter.source);
            sources.append(&button);
            buttons.push((kind, button));
        }
        bar.append(&sources);
        let unseen = gtk::CheckButton::with_label("Unseen only");
        unseen.set_active(saved_filter.unseen_only);
        let dismissed = gtk::CheckButton::with_label("Show dismissed");
        dismissed.set_active(saved_filter.show_dismissed);
        bar.append(&unseen);
        bar.append(&dismissed);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        bar.append(&spacer);
        let refresh_button = gtk::Button::from_icon_name("view-refresh-symbolic");
        refresh_button.set_tooltip_text(Some("Check the sources for new items"));
        refresh_button.add_css_class("flat");
        bar.append(&refresh_button);
        root.append(&bar);

        let banner = adw::Banner::new("");
        banner.set_button_label(Some("Dismiss"));
        root.append(&banner);

        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        let list_holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stack.add_named(&scrolled(&clamped(&list_holder, 900)), Some("list"));
        let empty = adw::StatusPage::new();
        stack.add_named(&empty, Some("empty"));
        root.append(&stack);

        let view = Rc::new(InboxView {
            root,
            ctx,
            banner,
            stack,
            list_holder,
            empty,
            refresh_button,
            filter: RefCell::new(saved_filter),
            refresh_errors: RefCell::new(vec![]),
            last_signature: Cell::new(0),
        });

        for (kind, button) in buttons {
            let weak = Rc::downgrade(&view);
            button.connect_toggled(move |b| {
                if b.is_active() {
                    if let Some(v) = weak.upgrade() {
                        v.filter.borrow_mut().source = kind;
                        v.redraw();
                    }
                }
            });
        }
        let weak = Rc::downgrade(&view);
        unseen.connect_toggled(move |b| {
            if let Some(v) = weak.upgrade() {
                v.filter.borrow_mut().unseen_only = b.is_active();
                v.redraw();
            }
        });
        let weak = Rc::downgrade(&view);
        dismissed.connect_toggled(move |b| {
            if let Some(v) = weak.upgrade() {
                v.filter.borrow_mut().show_dismissed = b.is_active();
                v.redraw();
            }
        });
        let weak = Rc::downgrade(&view);
        view.refresh_button.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.check_sources();
            }
        });
        let weak = Rc::downgrade(&view);
        view.banner.connect_button_clicked(move |b| {
            b.set_revealed(false);
            if let Some(v) = weak.upgrade() {
                v.refresh_errors.borrow_mut().clear();
            }
        });
        view
    }

    fn redraw(self: &Rc<Self>) {
        {
            let filter = self.filter.borrow();
            let mut v = self.ctx.view.borrow_mut();
            v.inbox_source = filter.source.map(|k| format!("{k:?}").to_lowercase());
            v.inbox_unseen_only = filter.unseen_only;
            v.inbox_show_dismissed = filter.show_dismissed;
        }
        self.ctx.save_view();
        self.last_signature.set(0);
        self.refresh(&self.ctx.controller.snapshot());
    }

    fn check_sources(self: &Rc<Self>) {
        self.refresh_button.set_sensitive(false);
        let view = self.clone();
        self.ctx
            .call::<RefreshResult>(method::INBOX_REFRESH, json!({}), move |result| {
                view.refresh_button.set_sensitive(true);
                match result {
                    Ok(r) => {
                        *view.refresh_errors.borrow_mut() = r.errors;
                        view.ctx.controller.load_inbox();
                        view.redraw();
                    }
                    Err(e) => view.ctx.report(&e),
                }
            });
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        let filter = self.filter.borrow().clone();
        let errors = self.refresh_errors.borrow().clone();
        let load_error = state.load_errors.get(&Area::Inbox).cloned();
        let sources_enabled = state
            .settings
            .as_ref()
            .map(|s| s.enabled_sources.len())
            .unwrap_or(0);
        let sig = signature(&(
            &state.inbox,
            &filter,
            &errors,
            &load_error,
            sources_enabled,
            state.loaded_once,
        ));
        if sig == self.last_signature.get() {
            return;
        }
        self.last_signature.set(sig);

        let message = load_error
            .map(|e| format!("The inbox could not be loaded: {e}"))
            .or_else(|| {
                (!errors.is_empty()).then(|| format!("Some sources failed: {}", errors.join("; ")))
            });
        self.banner.set_title(message.as_deref().unwrap_or(""));
        self.banner.set_revealed(message.is_some());

        clear_box(&self.list_holder);
        let items = filter_inbox(&state.inbox, &filter, "");
        if items.is_empty() {
            self.show_empty(state, &filter, sources_enabled);
            return;
        }
        self.stack.set_visible_child_name("list");
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        let now = chrono::Utc::now();
        for item in items {
            list.append(&self.item_row(item, now));
        }
        self.list_holder.append(&list);
    }

    fn show_empty(&self, state: &AppState, filter: &InboxFilter, sources_enabled: usize) {
        self.stack.set_visible_child_name("empty");
        if let Some(button) = self.empty.child() {
            self.empty.set_child(None::<&gtk::Widget>);
            drop(button);
        }
        if !state.inbox.is_empty() {
            self.empty.set_icon_name(Some("system-search-symbolic"));
            self.empty.set_title("Nothing matches these filters");
            self.empty.set_description(Some(
                "Try another source, or show seen and dismissed items.",
            ));
            let _ = filter;
            return;
        }
        self.empty.set_icon_name(Some("mail-unread-symbolic"));
        if sources_enabled == 0 {
            self.empty.set_title("No sources are enabled");
            self.empty.set_description(Some("Turn on Jira, GitHub or Slack to get tickets, pull requests and saved messages here."));
            let button = pill_button("Open source settings", true);
            button.set_halign(gtk::Align::Center);
            let ctx = self.ctx.clone();
            button.connect_clicked(move |_| {
                ctx.command(UiCommand::OpenSettings(SettingsPage::Sources))
            });
            self.empty.set_child(Some(&button));
        } else {
            self.empty.set_title("The inbox is empty");
            self.empty.set_description(Some("New tickets, review requests and saved messages appear here as the sources are polled."));
        }
    }

    fn item_row(
        self: &Rc<Self>,
        item: &SourceItem,
        now: chrono::DateTime<chrono::Utc>,
    ) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        row.set_title(&escape(&item.title));
        row.set_title_lines(2);
        let mut subtitle = format!(
            "{} {} - {} - {}",
            source_kind_label(item.source),
            escape(&item.external_id),
            escape(&item.status),
            relative_time(item.updated_at, now)
        );
        if !item.changes.is_empty() {
            subtitle.push_str(&format!("\nChanged: {}", escape(&item.changes.join("; "))));
        }
        row.set_subtitle(&subtitle);
        row.set_subtitle_lines(3);
        if !item.seen {
            row.add_css_class("heading");
            let dot = gtk::Box::new(gtk::Orientation::Vertical, 0);
            dot.add_css_class("sy-dot");
            dot.add_css_class("state-waiting");
            dot.set_valign(gtk::Align::Center);
            dot.set_tooltip_text(Some("Not seen yet"));
            row.add_prefix(&dot);
        }
        if item.dismissed {
            row.add_suffix(&dim_label("dismissed"));
        }

        let open = gtk::Button::from_icon_name("web-browser-symbolic");
        open.add_css_class("flat");
        open.set_valign(gtk::Align::Center);
        open.set_tooltip_text(Some("Open in the browser"));
        let url = item.url.clone();
        open.connect_clicked(move |_| open_uri(&url));
        row.add_suffix(&open);

        if !item.seen {
            let seen = gtk::Button::from_icon_name("object-select-symbolic");
            seen.add_css_class("flat");
            seen.set_valign(gtk::Align::Center);
            seen.set_tooltip_text(Some("Mark as seen"));
            let (ctx, id) = (self.ctx.clone(), item.id.clone());
            seen.connect_clicked(move |_| {
                let ctx2 = ctx.clone();
                ctx.call::<SourceItem>(method::INBOX_MARK_SEEN, json!({"id": id}), move |r| {
                    ctx2.handle(r, |_| {})
                });
            });
            row.add_suffix(&seen);
        }
        if !item.dismissed {
            let dismiss = gtk::Button::from_icon_name("window-close-symbolic");
            dismiss.add_css_class("flat");
            dismiss.set_valign(gtk::Align::Center);
            dismiss.set_tooltip_text(Some("Dismiss"));
            let (ctx, id) = (self.ctx.clone(), item.id.clone());
            dismiss.connect_clicked(move |_| {
                let ctx2 = ctx.clone();
                ctx.call::<SourceItem>(method::INBOX_DISMISS, json!({"id": id}), move |r| {
                    ctx2.handle(r, |_| {})
                });
            });
            row.add_suffix(&dismiss);
        }

        match &item.session_id {
            Some(session) => {
                let open_agent = gtk::Button::with_label("Open agent");
                open_agent.set_valign(gtk::Align::Center);
                let (ctx, session) = (self.ctx.clone(), session.clone());
                open_agent.connect_clicked(move |_| {
                    ctx.command(UiCommand::OpenAgent(session.clone(), None))
                });
                row.add_suffix(&open_agent);
            }
            None => {
                let send = gtk::Button::with_label("Send to agent");
                send.set_valign(gtk::Align::Center);
                send.add_css_class("suggested-action");
                let (ctx, id) = (self.ctx.clone(), item.id.clone());
                send.connect_clicked(move |_| ctx.command(UiCommand::SendToAgent(id.clone())));
                row.add_suffix(&send);
            }
        }
        row
    }
}
