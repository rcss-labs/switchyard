//! Inbox (design 12.5 screen 1): items from Jira, GitHub, Slack, Yumdrake and AWS with filters and "Send to agent".
//! The list is here; the open item is `item_view`.

use crate::connectors::{plain, set_code, set_mono};
use crate::ctx::{signature, Ctx, SettingsPage, UiCommand};
use crate::item_view::{item_number, tone_chip, ItemView};
use crate::multi_select::Multi;
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::RefreshResult;
use app_core::aws::{empty_words, login_commands, login_line, COPY_COMMAND};
use app_core::connectors::{has_yumdrake, source_problems, yumdrake_gone, Service, SourceProblem};
use app_core::markdown::preview;
use app_core::state::{AppState, Area, Connectors};
use app_core::viewmodel::*;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

/// How long an item the app picked stays before it counts as read.
const DWELL: std::time::Duration = std::time::Duration::from_millis(1_500);

pub struct InboxView {
    pub root: gtk::Box,
    /// The list and the open item side by side; they stack in a narrow window.
    pub split: adw::NavigationSplitView,
    ctx: Rc<Ctx>,
    banner: adw::Banner,
    // Calendar and held notifications
    hold_row: Rc<crate::hold_row::HoldRow>,
    /// A source that is on and needs the owner, above everything, an empty inbox included.
    problems: gtk::Box,
    problems_scroll: gtk::ScrolledWindow,
    /// The expired logins, outside the scroller, which gave a row that wraps only the height of
    /// one line.
    logins: gtk::Box,
    stack: gtk::Stack,
    list: gtk::ListBox,
    detail: ItemView,
    /// The items picked to act on together.
    multi: Rc<Multi>,
    back: gtk::Button,
    selected: RefCell<Option<String>>,
    /// The app picked the selected item, not the owner: it is read once it has stayed.
    by_itself: Cell<bool>,
    /// The wait for that, and the item it is for.
    dwell: RefCell<Option<(String, gtk::glib::SourceId)>>,
    /// The ids of the rows, for the neighbour of one that goes.
    listed_ids: RefCell<Vec<String>>,
    /// Items that left Core's list, or were put away, with words typed on them.
    kept: RefCell<Vec<SourceItem>>,
    /// Those of them that are listed only for that.
    gone: RefCell<std::collections::BTreeSet<String>>,
    /// Two or more were picked at the last look.
    was_many: Cell<bool>,
    /// The rows are being rebuilt: a selection now is not the owner's choice.
    rebuilding: Cell<bool>,
    empty: adw::StatusPage,
    refresh_button: gtk::Button,
    dismiss_all: gtk::Button,
    /// What "Dismiss all" would dismiss: the listed items that are not dismissed yet.
    dismissable: RefCell<Vec<String>>,
    filter: RefCell<InboxFilter>,
    /// The toggles that are undone when they hide an item that is asked for.
    all_sources: gtk::ToggleButton,
    /// The filter of Yumdrake, shown for a Core that has its connectors.
    yumdrake_runs: gtk::ToggleButton,
    /// The filter of AWS, shown for a Core that reads it.
    aws_items: gtk::ToggleButton,
    unseen_only: gtk::CheckButton,
    show_dismissed: gtk::CheckButton,
    refresh_errors: RefCell<Vec<String>>,
    /// What the list shows, and what the page shows: each is rebuilt only when it changes.
    last_signature: Cell<u64>,
    detail_signature: Cell<u64>,
    /// The item that was last asked to be read.
    opened: RefCell<Option<String>>,
}

impl InboxView {
    pub fn new(ctx: Rc<Ctx>) -> Rc<InboxView> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let saved_filter = {
            let v = ctx.view.borrow();
            InboxFilter {
                source: SourceKind::ALL
                    .iter()
                    .copied()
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
            (Some(SourceKind::Yumdrake), "Yumdrake"),
            (Some(SourceKind::Aws), "AWS"),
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
        // Calendar and held notifications
        let hold_row = crate::hold_row::HoldRow::new(ctx.clone());
        root.append(&hold_row.root);
        let logins = gtk::Box::new(gtk::Orientation::Vertical, 0);
        logins.set_widget_name("sy-aws-logins");
        crate::aws_card::wraps_like_a_column(&logins);
        root.append(&logins);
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
        let detail = ItemView::new(ctx.clone());
        let back = icon_button("go-previous-symbolic", "Back to the list");
        back.add_css_class("flat");
        back.set_halign(gtk::Align::Start);
        let detail_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        detail_column.append(&back);
        detail_column.append(&detail.root);
        let multi = Multi::new(ctx.clone());
        detail_column.append(&multi.pane);
        let split = adw::NavigationSplitView::new();
        split.set_sidebar(Some(&adw::NavigationPage::new(&scrolled(&list), "Inbox")));
        split.set_content(Some(&adw::NavigationPage::new(&detail_column, "Item")));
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
            hold_row,
            problems,
            problems_scroll,
            logins,
            stack,
            list,
            detail,
            multi,
            back,
            selected: RefCell::new(None),
            by_itself: Cell::new(false),
            dwell: RefCell::new(None),
            listed_ids: RefCell::default(),
            kept: RefCell::default(),
            gone: RefCell::default(),
            was_many: Cell::new(false),
            rebuilding: Cell::new(false),
            empty,
            refresh_button,
            dismiss_all,
            all_sources: buttons[0].1.clone(),
            yumdrake_runs: buttons[4].1.clone(),
            aws_items: buttons[5].1.clone(),
            unseen_only: unseen.clone(),
            show_dismissed: dismissed.clone(),
            dismissable: RefCell::new(vec![]),
            filter: RefCell::new(saved_filter),
            refresh_errors: RefCell::new(vec![]),
            last_signature: Cell::new(0),
            detail_signature: Cell::new(0),
            opened: RefCell::new(None),
        });

        // Both draw the list again.
        let again = |weak: std::rc::Weak<InboxView>| {
            move || {
                if let Some(v) = weak.upgrade() {
                    v.refresh(&v.ctx.controller.snapshot());
                }
            }
        };
        let changing = view.detail.changing();
        changing.connect_discarded(again(Rc::downgrade(&view)));
        changing.connect_menu_closed(again(Rc::downgrade(&view)));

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
            v.multi.clear();
            // A click or an arrow key: read at once.
            v.by_itself.set(false);
            v.split.set_show_content(true);
            if v.selected.borrow().as_deref() != Some(id.as_str()) {
                *v.selected.borrow_mut() = Some(id);
                v.refresh(&v.ctx.controller.snapshot());
            }
        });
        // In a narrow window the row that is selected already leads to its item too.
        let weak = Rc::downgrade(&view);
        view.list.connect_row_activated(move |_, _| {
            if let Some(v) = weak.upgrade() {
                v.multi.clear();
                v.by_itself.set(false);
                v.split.set_show_content(true);
                v.open_shown();
            }
        });
        let weak = Rc::downgrade(&view);
        view.multi.connect_changed(move || {
            if let Some(v) = weak.upgrade() {
                v.refresh(&v.ctx.controller.snapshot());
            }
        });
        // Space picks the row the keyboard is on.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&view);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(v) = weak.upgrade() else {
                return gtk::glib::Propagation::Proceed;
            };
            let row = v.list.focus_child().and_downcast::<gtk::ListBoxRow>();
            match row.filter(|row| key == gtk::gdk::Key::space && row.is_focus()) {
                Some(row) => {
                    v.multi.toggle(&row.widget_name());
                    gtk::glib::Propagation::Stop
                }
                None => gtk::glib::Propagation::Proceed,
            }
        });
        view.list.add_controller(keys);
        // An item is read, and marked seen, only when it is on screen.
        let weak = Rc::downgrade(&view);
        view.split.connect_show_content_notify(move |_| {
            if let Some(v) = weak.upgrade() {
                v.open_shown();
            }
        });
        let weak = Rc::downgrade(&view);
        view.root.connect_map(move |_| {
            let weak = weak.clone();
            gtk::glib::idle_add_local_once(move || {
                if let Some(v) = weak.upgrade() {
                    v.open_shown();
                }
            });
        });
        // Coming back to the inbox is looking at the item again.
        let weak = Rc::downgrade(&view);
        view.root.connect_unmap(move |_| {
            if let Some(v) = weak.upgrade() {
                *v.opened.borrow_mut() = None;
                v.stop_waiting();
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

    #[cfg(test)]
    pub(crate) fn selected_id(&self) -> Option<String> {
        self.selected.borrow().clone()
    }

    #[cfg(test)]
    pub(crate) fn page_adjustment(&self) -> gtk::Adjustment {
        self.detail.root.vadjustment()
    }

    #[cfg(test)]
    pub(crate) fn split_view(&self) -> adw::NavigationSplitView {
        self.split.clone()
    }

    /// For screenshots and tests: these items picked.
    pub fn pick(self: &Rc<Self>, ids: &[&str]) {
        for id in ids {
            self.multi.toggle(id);
        }
    }

    /// The owner asked for this item.
    pub fn show_item(self: &Rc<Self>, id: &str) {
        // One item was asked for: the picking is over.
        self.multi.picks.borrow_mut().clear();
        *self.selected.borrow_mut() = Some(id.to_string());
        self.by_itself.set(false);
        self.last_signature.set(0);
        self.split.set_show_content(true);
        let state = self.ctx.controller.snapshot();
        if let Some(item) = state.inbox.iter().find(|i| i.id == id) {
            let filter = self.filter.borrow().clone();
            // Each toggle draws again by itself.
            if filter.source.is_some_and(|source| source != item.source) {
                self.all_sources.set_active(true);
            }
            if filter.unseen_only && item.seen {
                self.unseen_only.set_active(false);
            }
            if item.dismissed && !filter.show_dismissed {
                self.show_dismissed.set_active(true);
            }
        }
        self.refresh(&state);
    }

    /// For screenshots: one item, its page scrolled down.
    pub fn show_for_screen(self: &Rc<Self>, id: &str, scroll: f64) {
        self.show_item(id);
        let view = self.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
            view.detail.root.vadjustment().set_value(scroll);
        });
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

    pub fn check_sources(self: &Rc<Self>) {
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
        // Calendar and held notifications
        self.hold_row.refresh(state);
        let runs = has_yumdrake(&state.connectors);
        self.yumdrake_runs.set_visible(runs);
        // A filter that was saved and has no button now would hide everything.
        if yumdrake_gone(&state.connectors) && self.yumdrake_runs.is_active() {
            let all = self.all_sources.clone();
            gtk::glib::idle_add_local_once(move || all.set_active(true));
        }
        let aws = state.has(switchyard_proto::CAPABILITY_AWS_INBOX);
        let aws_source = aws
            && state
                .settings
                .as_ref()
                .is_some_and(|s| s.enabled_sources.contains(&SourceKind::Aws));
        self.aws_items.set_visible(aws_source);
        let known = state.is_connected() && state.settings.is_some();
        if known && !aws_source && self.aws_items.is_active() {
            let all = self.all_sources.clone();
            gtk::glib::idle_add_local_once(move || all.set_active(true));
        }
        let logins = match (&state.connectors, &state.aws) {
            (Connectors::Loaded(list), Some(answer)) if aws => login_commands(
                list.iter().find(|c| c.name == Service::Aws.name()),
                &answer.profiles,
            ),
            _ => vec![],
        };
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
        let link_bases = state
            .settings
            .as_ref()
            .map(|s| (&s.jira_base_url, &s.yumdrake_url));
        let mut items = self.listed(state, &filter);
        self.keep_written_on(state, &filter, &mut items);
        // The first unseen item is selected as soon as the inbox is there; when the selected one
        // leaves the list, its neighbour is.
        let open = {
            let current = self.selected.borrow().clone();
            let there = |id: &String| items.iter().any(|i| &i.id == id);
            current.clone().filter(there).or_else(|| {
                let before = self.listed_ids.borrow();
                let neighbour = current
                    .and_then(|gone| before.iter().position(|id| *id == gone))
                    .and_then(|at| {
                        let below = before[at + 1..].iter().find(|id| there(id));
                        below.or_else(|| before[..at].iter().rev().find(|id| there(id)))
                    })
                    .cloned();
                let picked = neighbour.or_else(|| {
                    let unseen = items.iter().find(|i| !i.seen);
                    unseen.or(items.first()).map(|i| i.id.clone())
                });
                self.detail.keyboard_away();
                self.by_itself.set(picked.is_some());
                picked
            })
        };
        *self.listed_ids.borrow_mut() = items.iter().map(|i| i.id.clone()).collect();
        let gone = self.gone.borrow().clone();
        let sig = signature(&(
            &gone,
            &problems,
            &items,
            &filter,
            &errors,
            &load_error,
            sources_enabled,
            state.loaded_once,
            link_bases,
            runs,
            (aws, aws_source, &logins),
        ));
        if sig != self.last_signature.get() {
            self.last_signature.set(sig);
            self.show_problems(&problems, &logins);
            let message = load_error
                .map(|e| format!("The inbox could not be loaded: {e}"))
                .or_else(|| {
                    (!errors.is_empty())
                        .then(|| format!("Some sources failed: {}", errors.join("; ")))
                });
            self.banner.set_title(message.as_deref().unwrap_or(""));
            self.banner.set_revealed(message.is_some());

            let there: Vec<&SourceItem> = items.iter().filter(|i| !gone.contains(&i.id)).collect();
            let ids = dismissable_ids(&there);
            self.dismiss_all.set_sensitive(!ids.is_empty());
            *self.dismissable.borrow_mut() = ids;
            if items.is_empty() {
                self.show_empty(state, &filter, sources_enabled);
            } else {
                self.stack.set_visible_child_name("list");
                self.fill_list(&items, open.as_deref(), state);
            }
        }
        self.multi.show(state, &items, open.as_deref(), &self.list);
        let many = self.multi.many();
        // A narrow window shows one side: what can be done with them is on the other.
        if many && !self.was_many.replace(many) {
            self.split.set_show_content(true);
        }
        self.was_many.set(many);
        self.detail.root.set_visible(!many);
        let Some(open) = open else {
            return;
        };
        *self.selected.borrow_mut() = Some(open.clone());
        // With several picked no item is on screen to be read.
        if self.multi.many() {
            self.stop_waiting();
            *self.opened.borrow_mut() = None;
            return;
        }
        self.show_open(state, &open);
        self.open_shown();
    }

    /// An item with words typed on it does not leave under the owner's hands: it stays listed,
    /// marked as gone, until they are sent or thrown away.
    fn keep_written_on(&self, state: &AppState, filter: &InboxFilter, items: &mut Vec<SourceItem>) {
        let mut kept = self.kept.borrow_mut();
        let actions = self.ctx.actions.borrow();
        let asks = self.ctx.asks.borrow();
        let holds = |id: &str| {
            !actions.text(id).trim().is_empty() || actions.is_drafting(id) || asks.holds(id, state)
        };
        if let Some(drawn) = self.detail.changing().drawn_item() {
            if holds(&drawn.id) && !kept.iter().any(|k| k.id == drawn.id) {
                kept.push(drawn);
            }
        }
        kept.retain(|k| holds(&k.id));
        let mut gone = self.gone.borrow_mut();
        gone.clear();
        let before = self.listed_ids.borrow();
        for item in kept.iter_mut() {
            let there = state.shown_item(&item.id);
            let away = there
                .as_ref()
                .is_none_or(|i| i.dismissed && !filter.show_dismissed);
            if let Some(now) = there {
                *item = now;
            }
            if !away || filter.source.is_some_and(|source| source != item.source) {
                continue;
            }
            gone.insert(item.id.clone());
            if !items.iter().any(|i| i.id == item.id) {
                let at = before.iter().position(|id| *id == item.id);
                items.insert(at.unwrap_or(items.len()).min(items.len()), item.clone());
            }
        }
    }

    /// What the filters let through. The open item stays although opening it made it seen.
    fn listed(&self, state: &AppState, filter: &InboxFilter) -> Vec<SourceItem> {
        let selected = self.selected.borrow().clone();
        let any_seen = InboxFilter {
            unseen_only: false,
            ..filter.clone()
        };
        filter_inbox(&state.inbox, &any_seen, "")
            .into_iter()
            .filter(|i| {
                !filter.unseen_only
                    || !i.seen
                    || selected.as_deref() == Some(i.id.as_str())
                    || self.multi.picks.borrow().contains(&i.id)
            })
            .cloned()
            .collect()
    }

    fn fill_list(self: &Rc<Self>, items: &[SourceItem], open: Option<&str>, state: &AppState) {
        let now = chrono::Utc::now();
        let had_focus = self.list.focus_child().is_some();
        // Rebuilding the rows must not count as the owner picking one.
        self.rebuilding.set(true);
        self.list.unselect_all();
        clear_list(&self.list);
        self.multi.forget_rows();
        let mut chosen: Option<gtk::ListBoxRow> = None;
        for item in items {
            let row = self.item_row(item, state, now);
            row.set_widget_name(&item.id);
            if self.gone.borrow().contains(&item.id) {
                if let Some(words) = row.child().and_downcast::<gtk::Box>() {
                    let said = dim_label("No longer in the Inbox");
                    said.add_css_class("caption");
                    words.append(&said);
                }
            }
            self.multi.decorate(&row, &item.id);
            self.list.append(&row);
            if Some(item.id.as_str()) == open {
                chosen = Some(row);
            }
        }
        if let Some(row) = chosen {
            self.list.select_row(Some(&row));
            // The arrow keys go on from where they were.
            if had_focus {
                row.grab_focus();
            }
        }
        self.rebuilding.set(false);
    }

    /// The page of the selected item, rebuilt only when something on it changed.
    fn show_open(self: &Rc<Self>, state: &AppState, id: &str) {
        let kept = || self.kept.borrow().iter().find(|k| k.id == id).cloned();
        let Some(item) = state.shown_item(id).or_else(kept) else {
            return;
        };
        let reading = state.readings.get(id);
        self.detail.set_reading(reading.is_some_and(|r| r.opening));
        self.detail.sync_actions();
        self.detail.sync_ready(&item, state, false);
        let link_bases = state
            .settings
            .as_ref()
            .map(|s| (&s.jira_base_url, &s.yumdrake_url));
        // Being seen and being read change nothing on the page.
        let mut drawn = item.clone();
        drawn.seen = true;
        drawn.changes.clear();
        let sig = signature(&(&drawn, reading.map(|r| (&r.error, &r.changes)), link_bases));
        let changing = self.detail.changing();
        changing.set_gone(self.gone.borrow().contains(id));
        // An open list stays open: the page is drawn when it closes.
        let same = changing.drawn_item().is_some_and(|d| d.id == item.id);
        if sig == self.detail_signature.get() || same && changing.menu_open() {
            return;
        }
        self.detail_signature.set(sig);
        self.detail.show(&item, reading, state.settings.as_ref());
    }

    /// Reads the item on screen: when it came on screen, and when the list says that it changed.
    /// One that the app picked is read, and so marked seen, only after it has stayed for a moment.
    fn open_shown(self: &Rc<Self>) {
        let hidden =
            self.multi.many() || (self.split.is_collapsed() && !self.split.shows_content());
        if hidden || !self.root.is_mapped() {
            *self.opened.borrow_mut() = None;
            self.stop_waiting();
            return;
        }
        let Some(id) = self.selected.borrow().clone() else {
            self.stop_waiting();
            return;
        };
        let new = self.opened.borrow().as_deref() != Some(id.as_str());
        if new && self.by_itself.get() {
            let waiting = self
                .dwell
                .borrow()
                .as_ref()
                .is_some_and(|(of, _)| *of == id);
            if !waiting {
                self.stop_waiting();
                let (weak, of) = (Rc::downgrade(self), id.clone());
                let source = gtk::glib::timeout_add_local_once(DWELL, move || {
                    let Some(view) = weak.upgrade() else { return };
                    // Forgotten, not removed: it has run.
                    view.dwell.borrow_mut().take();
                    if view.selected.borrow().as_deref() == Some(of.as_str()) {
                        view.by_itself.set(false);
                        view.open_shown();
                    }
                });
                *self.dwell.borrow_mut() = Some((id, source));
            }
            return;
        }
        self.stop_waiting();
        let state = self.ctx.controller.snapshot();
        let listed = state.inbox.iter().any(|i| i.id == id);
        if (new || state.is_stale(&id)) && state.is_connected() && listed {
            *self.opened.borrow_mut() = Some(id.clone());
            self.ctx.controller.open_item(&id);
        }
        if self.opened.borrow().as_deref() == Some(id.as_str()) {
            if let Some(item) = state.shown_item(&id) {
                self.detail.sync_ready(&item, &state, true);
            }
        }
    }

    fn stop_waiting(&self) {
        if let Some((_, source)) = self.dwell.borrow_mut().take() {
            source.remove();
        }
    }

    /// An expired AWS login: the command to run, which Switchyard never runs itself.
    fn login_row(&self, at: usize, command: &str) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.add_css_class("sy-problem");
        let glyph = gtk::Label::new(Some("▲"));
        glyph.add_css_class("sy-conn-problem");
        glyph.set_valign(gtk::Align::Center);
        let line = login_line(command);
        let words = plain("");
        let mono = line.len() - command.len()..line.len();
        set_mono(&words, &line, std::slice::from_ref(&mono));
        words.set_hexpand(true);
        // Not selectable: a selectable label that wraps got too little height in a narrow window.
        words.set_widget_name(&format!("sy-aws-login-{at}"));
        let copy = gtk::Button::with_label(COPY_COMMAND);
        copy.set_valign(gtk::Align::Center);
        copy.set_widget_name(&format!("sy-aws-copy-{at}"));
        let spoken = format!("{COPY_COMMAND}: {command}");
        copy.update_property(&[gtk::accessible::Property::Label(&spoken)]);
        let (ctx, command) = (self.ctx.clone(), command.to_string());
        copy.connect_clicked(move |button| {
            button.clipboard().set_text(&command);
            ctx.toast("Command copied");
        });
        row.append(&glyph);
        row.append(&words);
        row.append(&copy);
        self.logins.append(&row);
    }

    fn show_problems(&self, problems: &[SourceProblem], logins: &[String]) {
        clear_box(&self.problems);
        clear_box(&self.logins);
        // Two rows stand whole above the list; the rest is said in a line, so that the list
        // keeps its room.
        for (at, command) in logins.iter().take(2).enumerate() {
            self.login_row(at, command);
        }
        if logins.len() > 2 {
            let more = plain(&format!("{} more: see Settings", logins.len() - 2));
            more.add_css_class("sy-problem");
            more.set_widget_name("sy-aws-login-more");
            self.logins.append(&more);
        }
        self.problems_scroll.set_visible(!problems.is_empty());
        for problem in problems {
            let name = problem.service.name();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.add_css_class("sy-problem");
            let glyph = gtk::Label::new(Some("▲"));
            glyph.add_css_class("sy-conn-problem");
            glyph.set_valign(gtk::Align::Center);
            let words = plain("");
            set_code(&words, &problem.line());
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
        let (none, empty) = empty_words(
            has_yumdrake(&state.connectors),
            state.has(switchyard_proto::CAPABILITY_AWS_INBOX),
        );
        if sources_enabled == 0 {
            self.empty.set_title("No sources are enabled");
            self.empty.set_description(Some(none));
            let button = pill_button("Open source settings", true);
            button.set_halign(gtk::Align::Center);
            let ctx = self.ctx.clone();
            button.connect_clicked(move |_| {
                ctx.command(UiCommand::OpenSettings(SettingsPage::Sources))
            });
            self.empty.set_child(Some(&button));
        } else {
            self.empty.set_title("The inbox is empty");
            self.empty.set_description(Some(empty));
        }
    }

    /// One row of the list: what it is, where it stands, its title and one quiet line.
    fn item_row(
        &self,
        item: &SourceItem,
        state: &AppState,
        now: chrono::DateTime<chrono::Utc>,
    ) -> gtk::ListBoxRow {
        // Everything here comes from outside: shown as plain text, never as markup.
        let one_line = |text: &str| {
            let l = label(text);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            l
        };
        let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
        column.add_css_class("sy-inbox-row");

        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        if !item.seen {
            let dot = gtk::Box::new(gtk::Orientation::Vertical, 0);
            dot.add_css_class("sy-dot");
            dot.add_css_class("state-waiting");
            dot.set_valign(gtk::Align::Center);
            dot.set_tooltip_text(Some("Not seen yet"));
            top.append(&dot);
        }
        let detail = item.detail.as_ref();
        let what = match item_number(item) {
            Some(number) => number.to_string(),
            None => source_kind_label(item.source).to_string(),
        };
        let kind = detail.map(|d| d.type_label.as_str()).unwrap_or("");
        let what = if kind.is_empty() {
            what
        } else {
            format!("{what} \u{b7} {kind}")
        };
        if item.source == SourceKind::Aws {
            top.append(&crate::item_view::aws_icon());
        }
        let what = one_line(&what);
        what.add_css_class("caption");
        what.add_css_class("dim-label");
        top.append(&what);
        match detail.and_then(|d| d.chips.first()) {
            Some(chip_of) => top.append(&tone_chip(chip_of)),
            // An alarm or a cost has no status to show; a Slack one says only how it got here.
            None if !matches!(item.source, SourceKind::Slack | SourceKind::Aws) => {
                top.append(&chip(&item.status, "sy-tone-neutral"))
            }
            None => {}
        }
        let time = dim_label(&relative_time(item.updated_at, now));
        time.add_css_class("caption");
        time.set_hexpand(true);
        time.set_xalign(1.0);
        top.append(&time);
        if let Some(link) = item_link(item, state.settings.as_ref()) {
            let open = icon_button("adw-external-link-symbolic", &link.label);
            open.add_css_class("flat");
            open.add_css_class("sy-row-link");
            open.update_property(&[gtk::accessible::Property::Label(&link.label)]);
            open.connect_clicked(move |_| open_uri(&link.url));
            top.append(&open);
        }
        column.append(&top);

        let title = label(&item.title);
        title.set_widget_name("sy-row-title");
        title.set_wrap(true);
        title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        title.set_lines(2);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        if !item.seen {
            title.add_css_class("heading");
        }
        column.append(&title);

        match detail.and_then(|d| d.digest.as_ref()).map(|d| d.state) {
            Some(DigestState::Working) => {
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                let spinner = gtk::Spinner::new();
                spinner.set_spinning(true);
                line.append(&spinner);
                let words = one_line("Summarizing\u{2026}");
                words.add_css_class("caption");
                words.add_css_class("sy-info-text");
                line.append(&words);
                column.append(&line);
            }
            Some(DigestState::Failed) => {
                let words = one_line("No summary");
                words.add_css_class("caption");
                words.add_css_class("sy-bad-text");
                column.append(&words);
            }
            _ => {
                let text = started_by(item).unwrap_or_else(|| preview(&item.body));
                if !text.is_empty() {
                    let words = one_line(&text);
                    words.add_css_class("caption");
                    words.add_css_class("dim-label");
                    words.set_xalign(if app_core::markdown::is_rtl(&text) {
                        1.0
                    } else {
                        0.0
                    });
                    column.append(&words);
                }
            }
        }

        let badges = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        if !item.changes.is_empty() {
            badges.append(&chip("Updated", "sy-tone-attention"));
        }
        if let Some(agent) = item.session_id.as_ref().and_then(|id| state.agents.get(id)) {
            let name = one_line(&format!("Agent: {}", agent.name));
            name.add_css_class("caption");
            name.add_css_class("dim-label");
            badges.append(&name);
        }
        if item.dismissed {
            badges.append(&chip("Dismissed", "sy-tone-neutral"));
        }
        if badges.first_child().is_some() {
            column.append(&badges);
        }

        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&column));
        row.update_property(&[gtk::accessible::Property::Label(&item.title)]);
        row
    }
}

/// Who started a run of somebody else: its second chip. None for the owner's own and other sources.
fn started_by(item: &switchyard_proto::SourceItem) -> Option<String> {
    let chips = &item.detail.as_ref()?.chips;
    let name = chips
        .get(1)
        .filter(|_| item.source == SourceKind::Yumdrake)?;
    Some(name.text.clone())
}
