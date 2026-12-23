//! Inbox (design 12.5 screen 1): items from Jira, GitHub and Slack with filters and "Send to agent".

use crate::connectors::plain;
use crate::ctx::{signature, Ctx, SettingsPage, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::RefreshResult;
use app_core::connectors::{source_problems, SourceProblem};
use app_core::state::{AppState, Area, Connectors};
use app_core::viewmodel::*;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

pub struct InboxView {
    pub root: gtk::Box,
    /// The list and the open item side by side; they stack in a narrow window.
    pub split: adw::NavigationSplitView,
    ctx: Rc<Ctx>,
    banner: adw::Banner,
    /// A source that is on and needs the owner, above everything, an empty inbox included.
    problems: gtk::Box,
    problems_scroll: gtk::ScrolledWindow,
    stack: gtk::Stack,
    list: gtk::ListBox,
    detail: gtk::Box,
    back: gtk::Button,
    selected: RefCell<Option<String>>,
    /// The rows are being rebuilt: a selection now is not the owner's choice.
    rebuilding: Cell<bool>,
    empty: adw::StatusPage,
    refresh_button: gtk::Button,
    dismiss_all: gtk::Button,
    /// What "Dismiss all" would dismiss: the listed items that are not dismissed yet.
    dismissable: RefCell<Vec<String>>,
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
        let dismiss_all = gtk::Button::with_label("Dismiss all");
        dismiss_all.set_sensitive(false);
        bar.append(&dismiss_all);
        let refresh_button =
            icon_button("view-refresh-symbolic", "Check the sources for new items");
        refresh_button.add_css_class("flat");
        bar.append(&refresh_button);
        // In the smallest window the filters scroll sideways, and do not widen the page.
        let filters = gtk::ScrolledWindow::new();
        filters.set_child(Some(&bar));
        filters.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        filters.set_propagate_natural_height(true);
        root.append(&filters);

        let banner = adw::Banner::new("");
        // Source errors come from outside: plain text.
        banner.set_use_markup(false);
        banner.set_button_label(Some("Dismiss"));
        root.append(&banner);
        let problems = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let problems_scroll = scrolled(&problems);
        // Three rows of a small window scroll rather than push the list away.
        problems_scroll.set_vexpand(false);
        problems_scroll.set_propagate_natural_height(true);
        problems_scroll.set_max_content_height(180);
        problems_scroll.set_visible(false);
        root.append(&problems_scroll);

        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk::SelectionMode::Single);
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 12);
        detail.set_margin_top(12);
        detail.set_margin_bottom(16);
        detail.set_margin_start(16);
        detail.set_margin_end(16);
        let back = icon_button("go-previous-symbolic", "Back to the list");
        back.add_css_class("flat");
        back.set_halign(gtk::Align::Start);
        let detail_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        detail_column.append(&back);
        detail_column.append(&detail);
        let split = adw::NavigationSplitView::new();
        split.set_sidebar(Some(&adw::NavigationPage::new(&scrolled(&list), "Inbox")));
        split.set_content(Some(&adw::NavigationPage::new(
            &scrolled(&detail_column),
            "Item",
        )));
        split.set_min_sidebar_width(280.0);
        split.set_max_sidebar_width(560.0);
        split.set_sidebar_width_fraction(0.42);
        split.set_vexpand(true);
        split
            .bind_property("collapsed", &back, "visible")
            .sync_create()
            .build();
        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        stack.add_named(&split, Some("list"));
        let empty = adw::StatusPage::new();
        stack.add_named(&empty, Some("empty"));
        root.append(&stack);

        let view = Rc::new(InboxView {
            root,
            split,
            ctx,
            banner,
            problems,
            problems_scroll,
            stack,
            list,
            detail,
            back,
            selected: RefCell::new(None),
            rebuilding: Cell::new(false),
            empty,
            refresh_button,
            dismiss_all,
            dismissable: RefCell::new(vec![]),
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
        view.dismiss_all.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.confirm_dismiss_all();
            }
        });
        let weak = Rc::downgrade(&view);
        view.back.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.split.set_show_content(false);
            }
        });
        let weak = Rc::downgrade(&view);
        view.list.connect_row_selected(move |_, row| {
            let (Some(v), Some(row)) = (weak.upgrade(), row) else {
                return;
            };
            if v.rebuilding.get() {
                return;
            }
            let id = row.widget_name().to_string();
            if v.selected.borrow().as_deref() != Some(id.as_str()) {
                *v.selected.borrow_mut() = Some(id);
                v.last_signature.set(0);
                v.refresh(&v.ctx.controller.snapshot());
            }
            v.split.set_show_content(true);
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

    fn confirm_dismiss_all(self: &Rc<Self>) {
        // Taken now: what arrives while the question is open stays.
        let ids = self.dismissable.borrow().clone();
        if ids.is_empty() {
            return;
        }
        let (heading, body) = dismiss_all_question(ids.len());
        let dialog = adw::AlertDialog::new(Some(&heading), Some(body));
        dialog.add_responses(&[("cancel", "Cancel"), ("dismiss", "Dismiss")]);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let ctx = self.ctx.clone();
        dialog.connect_response(Some("dismiss"), move |_, _| {
            let ctx2 = ctx.clone();
            ctx.call::<Value>(method::INBOX_DISMISS_MANY, json!({"ids": ids}), move |r| {
                ctx2.handle(r, |_| {})
            });
        });
        dialog.present(Some(&self.root));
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
        let problems = match (&state.connectors, &state.settings) {
            (Connectors::Loaded(list), Some(settings)) if state.connect_supported => {
                source_problems(list, &settings.enabled_sources, &chrono::Local::now())
            }
            _ => vec![],
        };
        let sig = signature(&(
            &problems,
            &state.inbox,
            &filter,
            &errors,
            &load_error,
            sources_enabled,
            state.loaded_once,
            state.settings.as_ref().map(|s| &s.jira_base_url),
            &*self.selected.borrow(),
        ));
        if sig == self.last_signature.get() {
            return;
        }
        self.last_signature.set(sig);
        self.show_problems(&problems);

        let message = load_error
            .map(|e| format!("The inbox could not be loaded: {e}"))
            .or_else(|| {
                (!errors.is_empty()).then(|| format!("Some sources failed: {}", errors.join("; ")))
            });
        self.banner.set_title(message.as_deref().unwrap_or(""));
        self.banner.set_revealed(message.is_some());

        let items = filter_inbox(&state.inbox, &filter, "");
        let ids = dismissable_ids(&items);
        self.dismiss_all.set_sensitive(!ids.is_empty());
        *self.dismissable.borrow_mut() = ids;
        if items.is_empty() {
            self.show_empty(state, &filter, sources_enabled);
            return;
        }
        self.stack.set_visible_child_name("list");
        // The first item is open as soon as the inbox is, and again when the open one leaves the list.
        let open = {
            let current = self.selected.borrow().clone();
            match current.filter(|id| items.iter().any(|i| i.id == *id)) {
                Some(id) => id,
                None => items[0].id.clone(),
            }
        };
        *self.selected.borrow_mut() = Some(open.clone());
        let now = chrono::Utc::now();
        // Rebuilding the rows must not count as the owner picking one.
        self.rebuilding.set(true);
        self.list.unselect_all();
        clear_list(&self.list);
        let mut chosen: Option<gtk::ListBoxRow> = None;
        for item in &items {
            let row = self.item_row(item, now);
            row.set_widget_name(&item.id);
            self.list.append(&row);
            if item.id == open {
                chosen = Some(row.upcast());
            }
        }
        if let Some(row) = chosen {
            self.list.select_row(Some(&row));
        }
        self.rebuilding.set(false);
        if let Some(item) = items.iter().find(|i| i.id == open) {
            self.show_item(item, now);
        }
    }

    fn show_problems(&self, problems: &[SourceProblem]) {
        clear_box(&self.problems);
        self.problems_scroll.set_visible(!problems.is_empty());
        for problem in problems {
            let name = problem.service.name();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.add_css_class("sy-problem");
            let glyph = gtk::Label::new(Some("▲"));
            glyph.add_css_class("sy-conn-problem");
            glyph.set_valign(gtk::Align::Center);
            let words = plain(&problem.line());
            words.set_hexpand(true);
            words.set_widget_name(&format!("sy-problem-{name}"));
            let open = gtk::Button::with_label(&problem.button());
            open.set_valign(gtk::Align::Center);
            open.set_widget_name(&format!("sy-problem-open-{name}"));
            let (ctx, service) = (self.ctx.clone(), problem.service);
            open.connect_clicked(move |_| ctx.command(UiCommand::OpenConnector(service)));
            row.append(&glyph);
            row.append(&words);
            row.append(&open);
            self.problems.append(&row);
        }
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
            self.empty.set_description(Some("Turn on Jira, GitHub or Slack to get tickets, pull requests and marked Slack messages here."));
            let button = pill_button("Open source settings", true);
            button.set_halign(gtk::Align::Center);
            let ctx = self.ctx.clone();
            button.connect_clicked(move |_| {
                ctx.command(UiCommand::OpenSettings(SettingsPage::Sources))
            });
            self.empty.set_child(Some(&button));
        } else {
            self.empty.set_title("The inbox is empty");
            self.empty.set_description(Some("New tickets, review requests and marked Slack messages appear here as the sources are polled."));
        }
    }

    /// One row of the list: what it is, where it stands, and the link to its original.
    fn item_row(
        self: &Rc<Self>,
        item: &SourceItem,
        now: chrono::DateTime<chrono::Utc>,
    ) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        // Everything here comes from outside: shown as plain text, never as markup.
        row.set_use_markup(false);
        row.set_title(&item.title);
        row.set_title_lines(2);
        row.set_subtitle(&format!(
            "{} {} - {} - {}",
            source_kind_label(item.source),
            item.external_id,
            item.status,
            relative_time(item.updated_at, now)
        ));
        row.set_subtitle_lines(1);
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
        let settings = self.ctx.controller.snapshot().settings;
        if let Some(link) = item_link(item, settings.as_ref()) {
            let open = icon_button("adw-external-link-symbolic", &link.label);
            open.add_css_class("flat");
            open.update_property(&[gtk::accessible::Property::Label(&link.label)]);
            open.connect_clicked(move |_| open_uri(&link.url));
            row.add_suffix(&open);
        }
        row
    }

    /// The open item: its text and what can be done with it.
    fn show_item(self: &Rc<Self>, item: &SourceItem, now: chrono::DateTime<chrono::Utc>) {
        clear_box(&self.detail);
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let kind = chip(source_kind_label(item.source), "");
        heading.append(&kind);
        let id = label(&item.external_id);
        id.add_css_class("sy-key");
        heading.append(&id);
        heading.append(&chip(&item.status, ""));
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        heading.append(&spacer);
        heading.append(&dim_label(&relative_time(item.updated_at, now)));
        self.detail.append(&heading);

        let title = label(&item.title);
        title.add_css_class("title-2");
        title.set_wrap(true);
        title.set_selectable(true);
        self.detail.append(&title);

        let actions = gtk::FlowBox::new();
        actions.set_selection_mode(gtk::SelectionMode::None);
        actions.set_homogeneous(false);
        actions.set_column_spacing(8);
        actions.set_row_spacing(8);
        actions.set_max_children_per_line(6);
        match &item.session_id {
            Some(session) => {
                let open_agent = gtk::Button::with_label("Open agent");
                let (ctx, session) = (self.ctx.clone(), session.clone());
                open_agent.connect_clicked(move |_| {
                    ctx.command(UiCommand::OpenAgent(session.clone(), None))
                });
                actions.append(&open_agent);
            }
            None => {
                let send = gtk::Button::with_label("Send to agent");
                send.add_css_class("suggested-action");
                let (ctx, id) = (self.ctx.clone(), item.id.clone());
                send.connect_clicked(move |_| ctx.command(UiCommand::SendToAgent(id.clone())));
                actions.append(&send);
            }
        }
        if !item.seen {
            let seen = gtk::Button::with_label("Mark as seen");
            let (ctx, id) = (self.ctx.clone(), item.id.clone());
            seen.connect_clicked(move |_| {
                let ctx2 = ctx.clone();
                ctx.call::<SourceItem>(method::INBOX_MARK_SEEN, json!({"id": id}), move |r| {
                    ctx2.handle(r, |_| {})
                });
            });
            actions.append(&seen);
        }
        if !item.dismissed {
            let dismiss = gtk::Button::with_label("Dismiss");
            let (ctx, id) = (self.ctx.clone(), item.id.clone());
            dismiss.connect_clicked(move |_| {
                let ctx2 = ctx.clone();
                ctx.call::<SourceItem>(method::INBOX_DISMISS, json!({"id": id}), move |r| {
                    ctx2.handle(r, |_| {})
                });
            });
            actions.append(&dismiss);
        }
        let settings = self.ctx.controller.snapshot().settings;
        if let Some(link) = item_link(item, settings.as_ref()) {
            let open = gtk::Button::with_label(&link.label);
            open.set_tooltip_text(Some(&link.url));
            open.connect_clicked(move |_| open_uri(&link.url));
            actions.append(&open);
        }
        self.detail.append(&actions);
        self.detail
            .append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        if let Some(text) = item_text(item) {
            let body = label(&text);
            body.set_wrap(true);
            body.set_selectable(true);
            self.detail.append(&body);
        }
        if !item.changes.is_empty() {
            let changes = group("Changed", "");
            for change in &item.changes {
                let row = adw::ActionRow::new();
                row.set_use_markup(false);
                row.set_title(change);
                changes.add(&row);
            }
            self.detail.append(&changes);
        }
    }
}
