//! Left pane: New agent, search, Inbox, the agents grouped by state, then Hosts and Settings.

use crate::ctx::{signature, Ctx, SettingsPage, UiCommand};
use crate::theme::state_css;
use crate::util::*;
use adw::prelude::*;
use app_core::questions::finished_turn;
use app_core::state::AppState;
use app_core::viewmodel::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    Inbox,
    Agent(String),
    Extensions,
    Usage,
    Machine,
    Settings(SettingsPage),
}

pub struct Sidebar {
    pub root: gtk::Box,
    pub search: gtk::SearchEntry,
    list: gtk::ListBox,
    footer: gtk::ListBox,
    ctx: Rc<Ctx>,
    last_signature: Cell<u64>,
    selection: RefCell<Selection>,
}

fn row_name(selection: &Selection) -> String {
    match selection {
        Selection::Inbox => "inbox".into(),
        Selection::Agent(id) => format!("agent:{id}"),
        Selection::Extensions => "extensions".into(),
        Selection::Usage => "usage".into(),
        Selection::Machine => "machine".into(),
        Selection::Settings(SettingsPage::Hosts) => "hosts".into(),
        Selection::Settings(_) => "settings".into(),
    }
}

fn nav_row(name: &str, icon: &str, title: &str, count: usize) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    line.set_margin_top(6);
    line.set_margin_bottom(6);
    line.set_margin_start(6);
    line.set_margin_end(6);
    line.append(&gtk::Image::from_icon_name(icon));
    let text = label(title);
    text.set_hexpand(true);
    if count > 0 {
        text.add_css_class("heading");
    }
    line.append(&text);
    if count > 0 {
        let badge = gtk::Label::new(Some(&count.to_string()));
        badge.add_css_class("sy-count");
        badge.set_valign(gtk::Align::Center);
        line.append(&badge);
    }
    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&line));
    row.set_widget_name(name);
    row
}

impl Sidebar {
    pub fn new(ctx: Rc<Ctx>) -> Rc<Sidebar> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search agents"));
        search.set_margin_start(8);
        search.set_margin_end(8);
        search.set_margin_top(8);
        search.set_margin_bottom(4);
        root.append(&search);

        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk::SelectionMode::Single);
        let scroller = scrolled(&list);
        root.append(&scroller);

        let footer = gtk::ListBox::new();
        footer.add_css_class("navigation-sidebar");
        footer.set_selection_mode(gtk::SelectionMode::Single);
        footer.append(&nav_row(
            "usage",
            "x-office-spreadsheet-symbolic",
            "Usage",
            0,
        ));
        footer.append(&nav_row("machine", "computer-symbolic", "Machine", 0));
        footer.append(&nav_row(
            "extensions",
            "application-x-addon-symbolic",
            "Skills & Plugins",
            0,
        ));
        footer.append(&nav_row("hosts", "network-server-symbolic", "Hosts", 0));
        footer.append(&nav_row(
            "settings",
            "emblem-system-symbolic",
            "Settings",
            0,
        ));
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        root.append(&footer);

        let sidebar = Rc::new(Sidebar {
            root,
            search,
            list,
            footer,
            ctx,
            last_signature: Cell::new(0),
            selection: RefCell::new(Selection::Inbox),
        });

        let weak = Rc::downgrade(&sidebar);
        sidebar.list.connect_row_activated(move |_, row| {
            if let Some(s) = weak.upgrade() {
                s.activated(row.widget_name().as_str());
            }
        });
        // The Delete key on the selected finished agent asks to remove it from the list.
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&sidebar);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(s) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let selected = match &*s.selection.borrow() {
                Selection::Agent(id) => Some(id.clone()),
                _ => None,
            };
            match (key, selected) {
                (gtk::gdk::Key::Delete, Some(id)) => {
                    s.ctx.command(UiCommand::RemoveAgents(vec![id]));
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        sidebar.list.add_controller(keys);
        let weak = Rc::downgrade(&sidebar);
        sidebar.footer.connect_row_activated(move |_, row| {
            if let Some(s) = weak.upgrade() {
                s.activated(row.widget_name().as_str());
            }
        });
        let weak = Rc::downgrade(&sidebar);
        sidebar.search.connect_search_changed(move |_| {
            if let Some(s) = weak.upgrade() {
                s.last_signature.set(0);
                s.ctx.command(UiCommand::Refresh);
            }
        });
        sidebar
    }

    fn activated(&self, name: &str) {
        let command = match name {
            "inbox" => UiCommand::OpenInbox,
            "extensions" => UiCommand::OpenExtensions,
            "usage" => UiCommand::OpenUsage,
            "machine" => UiCommand::OpenMachine,
            "hosts" => UiCommand::OpenSettings(SettingsPage::Hosts),
            "settings" => UiCommand::OpenSettings(SettingsPage::General),
            other => match other.strip_prefix("agent:") {
                Some(id) => UiCommand::OpenAgent(id.to_string(), None),
                None => return,
            },
        };
        self.ctx.command(command);
    }

    pub fn search_text(&self) -> String {
        self.search.text().to_string()
    }

    pub fn set_selection(&self, selection: &Selection) {
        *self.selection.borrow_mut() = selection.clone();
        self.apply_selection();
    }

    fn apply_selection(&self) {
        let wanted = row_name(&self.selection.borrow());
        let mut list_hit = false;
        let mut child = self.list.first_child();
        while let Some(widget) = child {
            if let Ok(row) = widget.clone().downcast::<gtk::ListBoxRow>() {
                if row.widget_name() == wanted {
                    self.list.select_row(Some(&row));
                    list_hit = true;
                }
            }
            child = widget.next_sibling();
        }
        if !list_hit {
            self.list.unselect_all();
        }
        let mut footer_hit = false;
        let mut child = self.footer.first_child();
        while let Some(widget) = child {
            if let Ok(row) = widget.clone().downcast::<gtk::ListBoxRow>() {
                if row.widget_name() == wanted {
                    self.footer.select_row(Some(&row));
                    footer_hit = true;
                }
            }
            child = widget.next_sibling();
        }
        if !footer_hit {
            self.footer.unselect_all();
        }
    }

    pub fn refresh(&self, state: &AppState) {
        let search = self.search_text();
        let groups = sidebar_groups(state, &search);
        let sig = signature(&(
            &groups,
            state.inbox_unseen(),
            &search,
            state.loaded_once,
            state.remove_supported,
        ));
        if sig == self.last_signature.get() {
            return;
        }
        self.last_signature.set(sig);
        clear_list(&self.list);
        self.list.append(&nav_row(
            "inbox",
            "mail-unread-symbolic",
            "Inbox",
            state.inbox_unseen(),
        ));

        let heading = label("AI Agents");
        heading.add_css_class("sy-group-header");
        let heading_row = gtk::ListBoxRow::new();
        heading_row.set_child(Some(&heading));
        heading_row.set_selectable(false);
        heading_row.set_activatable(false);
        self.list.append(&heading_row);

        if groups.is_empty() {
            let text = if search.is_empty() {
                "No agents yet"
            } else {
                "No agents match"
            };
            let empty = dim_label(text);
            empty.set_margin_start(12);
            empty.set_margin_top(4);
            let row = gtk::ListBoxRow::new();
            row.set_child(Some(&empty));
            row.set_selectable(false);
            row.set_activatable(false);
            self.list.append(&row);
        }
        for (group, agents) in &groups {
            let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let text = label(&format!(
                "{} ({})",
                group.label(),
                group_count(state, *group)
            ));
            text.add_css_class("sy-group-header");
            if let Some(class) = header_class(*group, agents) {
                text.add_css_class(class);
            }
            header.append(&text);
            let header_row = gtk::ListBoxRow::new();
            header_row.set_child(Some(&header));
            header_row.set_selectable(false);
            header_row.set_activatable(false);
            if *group == Group::Done && state.remove_supported != Some(false) {
                attach_menu(
                    &self.ctx,
                    &header_row,
                    "Remove all finished",
                    finished_agent_ids(state, &search),
                );
            }
            self.list.append(&header_row);
            for agent in agents {
                let row = agent_row(agent);
                if can_remove(state, agent) {
                    attach_menu(&self.ctx, &row, "Remove from list", vec![agent.id.clone()]);
                }
                self.list.append(&row);
            }
        }
        self.apply_selection();
    }
}

/// The colour of a group's header: not orange when nobody under it asks anything.
fn header_class(group: Group, agents: &[&switchyard_proto::Session]) -> Option<&'static str> {
    match group {
        Group::WaitingOnMe if agents.iter().all(|s| finished_turn(s)) => Some("finished"),
        Group::WaitingOnMe => Some("waiting"),
        Group::Failed => Some("failed"),
        _ => None,
    }
}

/// A right click on the row offers one action, which asks before it does anything.
fn attach_menu(ctx: &Rc<Ctx>, row: &gtk::ListBoxRow, text: &str, ids: Vec<String>) {
    let popover = gtk::Popover::new();
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    let button = gtk::Button::with_label(text);
    button.add_css_class("flat");
    popover.set_child(Some(&button));
    popover.set_parent(row);
    let (menu, ctx) = (popover.clone(), ctx.clone());
    button.connect_clicked(move |_| {
        menu.popdown();
        ctx.command(UiCommand::RemoveAgents(ids.clone()));
    });
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_SECONDARY);
    let menu = popover.clone();
    click.connect_pressed(move |_, _, x, y| {
        menu.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        menu.popup();
    });
    row.add_controller(click);
    row.connect_destroy(move |_| popover.unparent());
}

fn agent_row(agent: &switchyard_proto::Session) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    line.set_margin_top(6);
    line.set_margin_bottom(6);
    line.set_margin_start(6);
    line.set_margin_end(6);
    let dot = gtk::Box::new(gtk::Orientation::Vertical, 0);
    dot.add_css_class("sy-dot");
    dot.add_css_class(state_css(agent));
    dot.set_valign(gtk::Align::Center);
    line.append(&dot);

    let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
    text.set_hexpand(true);
    let title = label(&agent.name);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    text.append(&title);
    let detail = match agent.state {
        switchyard_proto::SessionState::WaitingOnMe => {
            format!(
                "{} · {}",
                agent_kind_label(agent.agent),
                // One line: a question may have several.
                app_core::questions::words(agent).replace('\n', " ")
            )
        }
        _ => format!(
            "{} · {}",
            agent_kind_label(agent.agent),
            state_label(agent.state)
        ),
    };
    let sub = dim_label(&detail);
    sub.add_css_class("caption");
    sub.add_css_class("sy-secondary");
    sub.set_ellipsize(gtk::pango::EllipsizeMode::End);
    text.append(&sub);
    line.append(&text);

    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&line));
    row.set_widget_name(&format!("agent:{}", agent.id));
    row.update_property(&[gtk::accessible::Property::Label(&format!(
        "{}, {}, {}",
        agent.name,
        agent_kind_label(agent.agent),
        state_label(agent.state)
    ))]);
    let _ = glib::Priority::DEFAULT;
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use switchyard_proto::{Session, SessionState, WaitingReason};

    #[test]
    fn a_header_over_finished_turns_only_is_not_orange() {
        let session = |reason| {
            let mut s = app_core::testing::sample_data().sessions.remove(0);
            s.state = SessionState::WaitingOnMe;
            s.waiting_reason = Some(reason);
            s.question = None;
            s
        };
        let done: Session = session(WaitingReason::Question);
        let asks = session(WaitingReason::Terminal);
        let class = |agents: &[&Session]| header_class(Group::WaitingOnMe, agents);
        assert_eq!(class(&[&done, &done]), Some("finished"));
        assert_eq!(class(&[&asks, &done]), Some("waiting"));
    }
}
