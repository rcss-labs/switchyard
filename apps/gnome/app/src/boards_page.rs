//! The page "Jira boards": the chosen board, "Send to Agent" first and the columns of Jira. The
//! words are in `app_core::boards`. Every text of a ticket is plain text, never markup.

use crate::connectors::plain;
use crate::ctx::{on_main, Ctx, UiCommand};
use crate::theme::state_css;
use crate::util::*;
use adw::prelude::*;
use app_core::boards::*;
use app_core::connectors::Service;
use app_core::state::AppState;
use app_core::viewmodel::state_label;
use app_core::RpcResult;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

/// What a dragged ticket carries, so that nothing else is taken for one.
const DRAG: &str = "sy-ticket:";
const COLUMN_WIDTH: i32 = 260;

/// A column in a ticket's menu: its place on the board, its name and its statuses.
type MoveTarget = (usize, String, Vec<String>);

pub struct BoardsPage {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    choice: gtk::DropDown,
    /// The boards the drop-down lists, by number and name.
    listed: RefCell<Vec<(u64, String)>>,
    board: Cell<u64>,
    /// The control "Assignee" with its name beside it.
    whose: gtk::Box,
    assignee: gtk::DropDown,
    /// The board and the entries the drop-down was filled with.
    people: RefCell<(u64, Vec<AssigneeOption>)>,
    showing: gtk::Label,
    sprint: gtk::Label,
    read: gtk::Label,
    refresh: gtk::Button,
    problem: gtk::Label,
    more: gtk::Label,
    /// "Send to Agent", which stays at the left while the columns of Jira scroll sideways.
    send_holder: gtk::Box,
    columns: gtk::Box,
    body: gtk::Box,
    /// The board on show and what each column was built from, "Send to Agent" first.
    drawn: RefCell<(u64, Vec<(u64, gtk::Box)>)>,
    shown: Cell<bool>,
    /// The page was just opened: the board on show is read from Jira once.
    opened: Cell<bool>,
    filling: Cell<bool>,
    chooser: RefCell<glib::WeakRef<adw::Dialog>>,
    asking: RefCell<glib::WeakRef<adw::Dialog>>,
    me: std::rc::Weak<BoardsPage>,
}

fn line(name: &str) -> gtk::Label {
    let label = plain("");
    label.set_widget_name(name);
    label.set_visible(false);
    label
}

fn say(label: &gtk::Label, text: &str) {
    label.set_text(text);
    label.set_visible(!text.is_empty());
}

fn small_button(name: String, text: &str) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    button.set_widget_name(&name);
    button.set_valign(gtk::Align::Center);
    button
}

fn card() -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.set_margin_top(8);
    card.set_margin_bottom(8);
    card.set_margin_start(10);
    card.set_margin_end(10);
    card
}

/// Whose tickets are shown. Names come from outside: plain text, never markup, cut when long.
fn assignee_choice() -> gtk::DropDown {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let name = label("");
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name.set_max_width_chars(24);
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            item.set_child(Some(&name));
        }
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let name = item.child().and_downcast::<gtk::Label>();
        let text = item.item().and_downcast::<gtk::StringObject>();
        if let (Some(name), Some(text)) = (name, text) {
            name.set_text(&text.string());
        }
    });
    let choice = gtk::DropDown::from_strings(&[]);
    choice.set_factory(Some(&factory));
    choice.set_widget_name("sy-board-assignee");
    choice
}

/// The list of a drop-down, which GTK keeps as one of its children.
fn popover_of(choice: &gtk::DropDown) -> Option<gtk::Popover> {
    std::iter::successors(choice.first_child(), |child| child.next_sibling())
        .find_map(|child| child.downcast().ok())
}

/// A column with its heading; the list in it is where the keyboard moves.
fn column(name: &str, title: &str) -> (gtk::Box, gtk::ListBox) {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    column.set_widget_name(name);
    column.set_size_request(COLUMN_WIDTH, -1);
    let heading = plain(title);
    heading.add_css_class("heading");
    column.append(&heading);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.set_valign(gtk::Align::Start);
    list.update_property(&[gtk::accessible::Property::Label(title)]);
    column.append(&list);
    (column, list)
}

impl BoardsPage {
    pub fn new(ctx: Rc<Ctx>) -> Rc<BoardsPage> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.set_margin_top(12);
        root.set_margin_bottom(12);
        root.set_margin_start(12);
        root.set_margin_end(12);
        let top = wrap_box(12, 8);
        let choice = gtk::DropDown::from_strings(&[]);
        choice.set_widget_name("sy-board-choice");
        choice.update_property(&[gtk::accessible::Property::Label("Board")]);
        let whose = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let assignee = assignee_choice();
        whose.append(&dim_label("Assignee"));
        whose.append(&assignee);
        let showing = line("sy-board-showing");
        showing.add_css_class("dim-label");
        let sprint = dim_label("");
        sprint.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let read = dim_label("");
        let refresh = gtk::Button::with_label("Refresh");
        refresh.set_widget_name("sy-board-refresh");
        for widget in [
            choice.upcast_ref::<gtk::Widget>(),
            whose.upcast_ref(),
            showing.upcast_ref(),
            sprint.upcast_ref(),
            read.upcast_ref(),
            refresh.upcast_ref(),
        ] {
            widget.set_valign(gtk::Align::Center);
            top.append(widget);
        }
        root.append(&top);
        let problem = line("sy-board-problem");
        problem.add_css_class("sy-conn-problem");
        let more = line("sy-board-more");
        more.add_css_class("dim-label");
        root.append(&problem);
        root.append(&more);
        let body = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let send_holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let left = scrolled(&send_holder);
        left.set_hexpand(false);
        let columns = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let scroller = scrolled(&columns);
        scroller.set_hscrollbar_policy(gtk::PolicyType::Automatic);
        body.append(&left);
        body.append(&scroller);
        root.append(&body);

        let page = Rc::new_cyclic(|me| BoardsPage {
            root,
            ctx,
            choice,
            listed: RefCell::default(),
            board: Cell::new(0),
            whose,
            assignee,
            people: RefCell::default(),
            showing,
            sprint,
            read,
            refresh,
            problem,
            more,
            send_holder,
            columns,
            body,
            drawn: RefCell::default(),
            shown: Cell::new(false),
            opened: Cell::new(false),
            filling: Cell::new(false),
            chooser: RefCell::default(),
            asking: RefCell::default(),
            me: me.clone(),
        });
        let weak = page.me.clone();
        page.choice.connect_selected_notify(move |choice| {
            let Some(page) = weak.upgrade().filter(|p| !p.filling.get()) else {
                return;
            };
            let id = page
                .listed
                .borrow()
                .get(choice.selected() as usize)
                .cloned();
            if let Some((id, _)) = id {
                page.board.set(id);
                page.redraw();
                page.read_from_jira();
            }
        });
        let weak = page.me.clone();
        page.assignee.connect_selected_notify(move |choice| {
            let Some(page) = weak.upgrade().filter(|p| !p.filling.get()) else {
                return;
            };
            let chosen = {
                let people = page.people.borrow();
                let option = people.1.get(choice.selected() as usize);
                option.map(|option| (people.0, option.filter.clone()))
            };
            if let Some((board, chosen)) = chosen {
                page.ctx.view.borrow_mut().set_board_assignee(board, chosen);
                page.ctx.save_view();
                // The list may change with the choice, and GTK crashes when the model is
                // replaced while it still reports the selection.
                page.redraw_later();
            }
        });
        // What changed while the list was open is listed once it is closed.
        if let Some(popover) = popover_of(&page.assignee) {
            let weak = page.me.clone();
            popover.connect_visible_notify(move |popover| {
                if let Some(page) = weak.upgrade().filter(|_| !popover.is_visible()) {
                    page.redraw_later();
                }
            });
        }
        let weak = page.me.clone();
        page.refresh.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.read_from_jira();
            }
        });
        // "read 1 min ago" moves on while nothing else does.
        let weak = page.me.clone();
        glib::timeout_add_seconds_local(30, move || match weak.upgrade() {
            Some(page) => {
                if page.shown.get() {
                    page.redraw();
                }
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        page
    }

    pub fn set_shown(&self, shown: bool) {
        if self.shown.replace(shown) != shown {
            self.opened.set(shown);
            self.ctx.controller.boards_show(shown);
        }
    }

    /// The question which status a moved ticket is to get.
    #[cfg(test)]
    pub(crate) fn question(&self) -> Option<adw::Dialog> {
        self.asking.borrow().upgrade().filter(|d| d.is_mapped())
    }

    #[cfg(test)]
    pub(crate) fn chooser(&self) -> Option<adw::Dialog> {
        self.chooser.borrow().upgrade()
    }

    /// The next refresh builds everything, to measure what that costs.
    #[cfg(test)]
    pub(crate) fn forget_drawn(&self) {
        self.drawn.take();
        clear_box(&self.send_holder);
        clear_box(&self.columns);
    }

    #[cfg(test)]
    pub(crate) fn problem_words(&self) -> String {
        self.problem.text().to_string()
    }

    fn redraw(&self) {
        self.refresh(&self.ctx.controller.snapshot());
    }

    fn redraw_later(&self) {
        let weak = self.me.clone();
        glib::idle_add_local_once(move || {
            if let Some(page) = weak.upgrade() {
                page.redraw();
            }
        });
    }

    fn read_from_jira(&self) {
        let (controller, ctx, id) = (
            self.ctx.controller.clone(),
            self.ctx.clone(),
            self.board.get(),
        );
        let button = self.refresh.clone();
        button.set_sensitive(false);
        on_main(
            move |done| controller.refresh_board(id, done),
            move |result: RpcResult<()>| {
                button.set_sensitive(true);
                if let Err(error) = result {
                    ctx.toast(&error.user_message());
                }
            },
        );
    }

    pub fn refresh(&self, state: &AppState) {
        let boards = state.boards.as_deref().unwrap_or_default();
        let listed: Vec<(u64, String)> = boards.iter().map(|b| (b.id, b.name.clone())).collect();
        if !listed.iter().any(|(id, _)| *id == self.board.get()) {
            self.board.set(listed.first().map_or(0, |(id, _)| *id));
        }
        let changed = *self.listed.borrow() != listed;
        if changed {
            self.filling.set(true);
            let names: Vec<&str> = listed.iter().map(|(_, name)| name.as_str()).collect();
            self.choice.set_model(Some(&string_list(&names)));
            let at = listed.iter().position(|(id, _)| *id == self.board.get());
            self.choice.set_selected(at.unwrap_or(0) as u32);
            self.filling.set(false);
            *self.listed.borrow_mut() = listed;
        }
        let held = boards.iter().find(|b| b.id == self.board.get());
        let placed = held.map(|v| placed(v, &state.board_moves));
        let view = placed.as_deref();
        self.choice.set_visible(view.is_some());
        self.refresh.set_visible(view.is_some());
        let problem = state
            .boards_error
            .clone()
            .or_else(|| view.and_then(|v| v.problem.clone()));
        let empty = state.boards.is_none() && problem.is_none();
        say(
            &self.problem,
            &problem.unwrap_or_else(|| match empty {
                true => "Loading...".into(),
                false => String::new(),
            }),
        );
        say(
            &self.more,
            if view.is_some_and(|v| v.more) {
                MORE
            } else {
                ""
            },
        );
        self.sprint
            .set_text(view.and_then(|v| v.sprint.as_deref()).unwrap_or_default());
        let now = chrono::Utc::now();
        let read = view.map(|v| match (v.read_at, &v.problem) {
            (None, None) => "Reading the board...".to_string(),
            _ => read_words(v.read_at, now),
        });
        self.read.set_text(&read.unwrap_or_default());
        let chosen = view.map_or_else(AssigneeFilter::default, |v| {
            self.ctx.view.borrow().board_assignee(v.id)
        });
        self.offer_assignees(view, &chosen);
        self.draw(state, view, &chosen);
        if view.is_some() && self.opened.replace(false) {
            self.read_from_jira();
        }
    }

    fn offer_assignees(&self, view: Option<&BoardView>, chosen: &AssigneeFilter) {
        self.whose.set_visible(view.is_some());
        let words = view.and_then(|v| shown_words(v, chosen));
        say(&self.showing, &words.unwrap_or_default());
        let Some(view) = view else {
            return;
        };
        if popover_of(&self.assignee).is_some_and(|p| p.is_visible()) {
            return;
        }
        let options = assignee_options(view, chosen);
        let at = selected_option(view, &options, chosen);
        let Some(current) = options.get(at) else {
            return;
        };
        let spoken = assignee_spoken(&current.label);
        self.filling.set(true);
        if self.people.borrow().1 != options {
            let names: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
            self.assignee.set_model(Some(&string_list(&names)));
        }
        self.assignee.set_selected(at as u32);
        self.filling.set(false);
        self.assignee
            .update_property(&[gtk::accessible::Property::Label(&spoken)]);
        *self.people.borrow_mut() = (view.id, options);
    }

    /// Rebuilds the columns whose content has changed and no other, so that an open menu stays;
    /// the keyboard stays where it was.
    fn draw(&self, state: &AppState, view: Option<&BoardView>, chosen: &AssigneeFilter) {
        let Some(view) = view else {
            if self.drawn.take().0 != 0 {
                clear_box(&self.send_holder);
                clear_box(&self.columns);
            }
            return;
        };
        let sends: Vec<_> = waiting(view).collect();
        let mut wanted = vec![crate::ctx::signature(&sends)];
        let base = state.settings.as_ref().map(|s| &s.jira_base_url);
        // A menu names the other columns, so it is made again when they change.
        let targets = state.has(CAPABILITY_BOARD_MOVES).then(|| {
            view.columns
                .iter()
                .map(|c| (&c.name, &c.status_ids))
                .collect::<Vec<_>>()
        });
        for jira in &view.columns {
            let shown: Vec<_> = filtered_tickets(view, jira, chosen)
                .into_iter()
                .map(|t| {
                    let agent = t.session_id.as_ref().and_then(|id| state.agents.get(id));
                    let moving = state.board_moves.contains_key(&(view.id, t.key.clone()));
                    (t, agent.map(|a| state_label(a.state)), moving)
                })
                .collect();
            wanted.push(crate::ctx::signature(&(&jira.name, shown, base, &targets)));
        }
        let same_board = {
            let drawn = self.drawn.borrow();
            drawn.0 == view.id && drawn.1.len() == wanted.len()
        };
        if same_board {
            let drawn = self.drawn.borrow();
            if drawn.1.iter().map(|(signature, _)| signature).eq(&wanted) {
                return;
            }
        }
        let focused = self.focused_name();
        let mut old = self.drawn.take().1;
        if !same_board {
            old.clear();
            clear_box(&self.send_holder);
            clear_box(&self.columns);
        }
        let mut old = old.into_iter();
        let mut before: Option<gtk::Box> = None;
        let mut drawn = Vec::with_capacity(wanted.len());
        for (at, signature) in wanted.into_iter().enumerate() {
            let old = old.next();
            let widget = match &old {
                Some((had, widget)) if *had == signature => widget.clone(),
                _ => {
                    let new = match at.checked_sub(1) {
                        None => self.send_column(view),
                        Some(at) => self.jira_column(view, &view.columns[at], chosen, state),
                    };
                    let holder = match at {
                        0 => &self.send_holder,
                        _ => &self.columns,
                    };
                    if let Some((_, widget)) = &old {
                        holder.remove(widget);
                    }
                    holder.insert_child_after(&new, before.as_ref());
                    new
                }
            };
            // "Send to Agent" is alone in its holder.
            before = (at > 0).then(|| widget.clone());
            drawn.push((signature, widget));
        }
        *self.drawn.borrow_mut() = (view.id, drawn);
        if let Some(name) = focused {
            let found = crate::util::find_named(self.body.upcast_ref(), &name);
            if let Some(widget) = found.filter(|w| !w.has_focus()) {
                widget.grab_focus();
            }
        }
    }

    fn jira_column(
        &self,
        view: &BoardView,
        jira: &BoardColumn,
        chosen: &AssigneeFilter,
        state: &AppState,
    ) -> gtk::Box {
        let (widget, list) = column("sy-board-column", &jira.name);
        let shown = filtered_tickets(view, jira, chosen);
        let urls: Vec<Option<String>> = shown
            .iter()
            .map(|t| link(t, state.settings.as_ref()).map(str::to_string))
            .collect();
        for (ticket, url) in shown.iter().zip(&urls) {
            list.append(&self.ticket_row(view, ticket, url.clone(), state));
        }
        if state.has(CAPABILITY_BOARD_MOVES) && !jira.status_ids.is_empty() {
            self.take_drops(&widget, view.id, jira.status_ids.clone());
        }
        list.set_visible(!shown.is_empty());
        let weak = self.me.clone();
        list.connect_row_activated(move |_, row| {
            let url = usize::try_from(row.index())
                .ok()
                .and_then(|at| urls.get(at));
            if let (Some(page), Some(Some(url))) = (weak.upgrade(), url) {
                page.open_url(url);
            }
        });
        widget
    }

    /// A column of Jira that a dragged ticket can be dropped on.
    fn take_drops(&self, column: &gtk::Box, board: u64, to: Vec<String>) {
        // The whole height takes the drop, also of an empty column.
        column.set_vexpand(true);
        let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::COPY);
        target.connect_enter(|target, _, _| {
            if let Some(column) = target.widget() {
                column.add_css_class("sy-board-drop");
            }
            gdk::DragAction::COPY
        });
        target.connect_leave(|target| {
            if let Some(column) = target.widget() {
                column.remove_css_class("sy-board-drop");
            }
        });
        let weak = self.me.clone();
        target.connect_drop(move |_, value, _, _| {
            let dragged = value.get::<String>().ok();
            let key = dragged
                .as_deref()
                .and_then(|d| d.strip_prefix(DRAG))
                .and_then(|d| d.strip_prefix(&format!("{board}:")));
            let (Some(page), Some(key)) = (weak.upgrade(), key) else {
                return false;
            };
            let state = page.ctx.controller.snapshot();
            let held = state.boards.iter().flatten().find(|b| b.id == board);
            let elsewhere = held.is_some_and(|view| {
                let view = placed(view, &state.board_moves);
                move_targets(&view, key).iter().any(|c| c.status_ids == to)
            });
            let moving = state.board_moves.contains_key(&(board, key.to_string()));
            if !elsewhere || moving {
                return false;
            }
            page.move_ticket(board, key, to.clone());
            true
        });
        column.add_controller(target);
    }

    fn move_ticket(&self, board: u64, key: &str, to: Vec<String>) {
        let ticket = MoveTicket {
            board_id: board,
            key: key.into(),
            to,
        };
        let (controller, ctx) = (self.ctx.controller.clone(), self.ctx.clone());
        let (weak, key) = (self.me.clone(), key.to_string());
        on_main(
            move |done| controller.move_ticket(ticket, done),
            move |result: RpcResult<TicketMoved>| {
                let page = weak.upgrade();
                match result {
                    Ok(answer) if !answer.moved && !answer.choose.is_empty() => {
                        if let Some(page) = &page {
                            page.ask_status(board, key, &answer.choose);
                        }
                    }
                    Ok(_) => {}
                    Err(error) => ctx.toast(&move_problem(&error)),
                }
                if let Some(page) = page {
                    page.redraw_later();
                }
            },
        );
        // Not at once: this is called while the drop is still being handled.
        self.redraw_later();
    }

    /// Several statuses would do: the owner picks one, or the ticket goes back.
    fn ask_status(&self, board: u64, key: String, choose: &[BoardStatus]) {
        let dialog = adw::Dialog::new();
        dialog.set_title("Move ticket");
        dialog.set_content_width(360);
        let content = card();
        content.set_spacing(8);
        content.append(&plain(&format!("Move {key} to:")));
        let chosen = Rc::new(Cell::new(false));
        let button = |name: &str, text: &str| {
            // Names from Jira: a label of its own reads no markup and no mnemonic.
            let words = gtk::Label::new(Some(text));
            words.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let button = gtk::Button::new();
            button.set_child(Some(&words));
            button.set_widget_name(name);
            button.update_property(&[gtk::accessible::Property::Label(text)]);
            content.append(&button);
            button
        };
        for status in choose {
            let pick = button(&format!("sy-move-to-{}", status.id), &status.name);
            let (weak, closing) = (self.me.clone(), dialog.downgrade());
            let (chosen, key, id) = (chosen.clone(), key.clone(), status.id.clone());
            pick.connect_clicked(move |_| {
                if chosen.replace(true) {
                    return;
                }
                if let Some(page) = weak.upgrade() {
                    page.move_ticket(board, &key, vec![id.clone()]);
                }
                if let Some(dialog) = closing.upgrade() {
                    dialog.close();
                }
            });
        }
        let closing = dialog.downgrade();
        button("sy-move-cancel", "Cancel").connect_clicked(move |_| {
            if let Some(dialog) = closing.upgrade() {
                dialog.close();
            }
        });
        // Also closed with Escape.
        let weak = self.me.clone();
        dialog.connect_closed(move |_| {
            if let Some(page) = weak.upgrade().filter(|_| !chosen.get()) {
                page.ctx.controller.cancel_move(board, &key);
                page.redraw_later();
            }
        });
        dialog.set_child(Some(&content));
        self.asking.borrow().set(Some(&dialog));
        dialog.present(Some(&self.root));
    }

    fn focused_name(&self) -> Option<String> {
        let mut widget = self
            .root
            .root()
            .and_then(|r| gtk::prelude::RootExt::focus(&r))?;
        if !widget.is_ancestor(&self.body) {
            return None;
        }
        loop {
            let name = widget.widget_name();
            if name.starts_with("sy-") {
                return Some(name.to_string());
            }
            widget = widget.parent()?;
        }
    }

    fn open_url(&self, url: &str) {
        #[cfg(test)]
        self.ctx.commanded.borrow_mut().push(format!("url {url}"));
        #[cfg(not(test))]
        open_uri(url);
    }

    fn send_column(&self, view: &BoardView) -> gtk::Box {
        let (widget, list) = column("sy-board-send", "Send to Agent");
        let hint = dim_label(DROP_HERE);
        hint.add_css_class("card");
        hint.set_xalign(0.5);
        hint.set_height_request(48);
        widget.insert_child_after(&hint, widget.first_child().as_ref());
        let mut any = false;
        for send in waiting(view) {
            any = true;
            list.append(&self.send_row(view.id, send));
        }
        list.set_visible(any);
        widget.set_vexpand(true);

        let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::COPY);
        let (weak, board) = (self.me.clone(), view.id);
        target.connect_drop(move |_, value, _, _| {
            let dragged = value.get::<String>().ok();
            let key = dragged
                .as_deref()
                .and_then(|d| d.strip_prefix(DRAG))
                .and_then(|d| d.strip_prefix(&format!("{board}:")));
            let (Some(page), Some(key)) = (weak.upgrade(), key) else {
                return false;
            };
            page.send(board, key, None, None);
            true
        });
        widget.add_controller(target);
        widget
    }

    /// Sends the ticket; an agent that had it already is opened.
    fn send(
        &self,
        board_id: u64,
        key: &str,
        repo_path: Option<String>,
        base_branch: Option<String>,
    ) {
        let ticket = SendTicket {
            board_id,
            key: key.into(),
            repo_path,
            base_branch,
        };
        let (controller, ctx) = (self.ctx.controller.clone(), self.ctx.clone());
        on_main(
            move |done| controller.send_ticket(ticket, done),
            move |result| answered(&ctx, result),
        );
    }

    fn retry(&self, board: u64, key: String) {
        let (controller, ctx) = (self.ctx.controller.clone(), self.ctx.clone());
        on_main(
            move |done| controller.retry_ticket(board, &key, done),
            move |result| answered(&ctx, result),
        );
    }

    fn remove(&self, board: u64, key: String) {
        let (controller, ctx) = (self.ctx.controller.clone(), self.ctx.clone());
        on_main(
            move |done| controller.remove_ticket(board, &key, done),
            move |result: RpcResult<serde_json::Value>| {
                if let Err(error) = result {
                    ctx.toast(&error.user_message());
                }
            },
        );
    }

    fn send_row(&self, board: u64, send: &BoardSend) -> gtk::ListBoxRow {
        let content = card();
        let key = dim_label(&send.key);
        key.add_css_class("caption");
        content.append(&key);
        content.append(&plain(&cut(&send.title, 300)));
        let state = plain(&send_line(send));
        if send.state == SendState::Failed {
            state.add_css_class("sy-conn-problem");
        } else {
            state.add_css_class("dim-label");
        }
        content.append(&state);
        let buttons = wrap_box(6, 6);
        let button = |what: &str, text: &str, act: Box<dyn Fn(&BoardsPage)>| {
            let button = small_button(format!("sy-send-{what}-{}", send.key), text);
            let spoken = format!("{text}: {}", send.key);
            button.update_property(&[gtk::accessible::Property::Label(&spoken)]);
            let weak = self.me.clone();
            button.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    act(&page);
                }
            });
            buttons.append(&button);
        };
        let key = send.key.clone();
        if send.state == SendState::NeedsYou {
            let send = send.clone();
            button(
                "choose",
                "Choose repository",
                Box::new(move |page| page.choose_repository(board, &send)),
            );
        }
        if send.state == SendState::Failed {
            if asks_in_progress(send) {
                button(
                    "meaning",
                    "Choose what In Progress means",
                    Box::new(|page| page.ctx.command(UiCommand::OpenConnector(Service::Jira))),
                );
            }
            let key = key.clone();
            button(
                "retry",
                "Retry",
                Box::new(move |page| page.retry(board, key.clone())),
            );
        }
        if send.state != SendState::Running {
            button(
                "remove",
                "Remove",
                Box::new(move |page| page.remove(board, key.clone())),
            );
        }
        content.append(&buttons);
        let row = gtk::ListBoxRow::new();
        row.set_widget_name(&format!("sy-send-{}", send.key));
        row.set_activatable(false);
        row.set_child(Some(&content));
        row
    }

    fn ticket_row(
        &self,
        view: &BoardView,
        ticket: &BoardTicket,
        url: Option<String>,
        state: &AppState,
    ) -> gtk::ListBoxRow {
        let board = view.id;
        let moving = state.board_moves.contains_key(&(board, ticket.key.clone()));
        let content = card();
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let key = dim_label(&ticket.key);
        key.add_css_class("caption");
        key.set_hexpand(true);
        top.append(&key);
        let mut targets = Vec::new();
        if moving {
            let spinner = gtk::Spinner::new();
            spinner.set_widget_name(&format!("sy-ticket-moving-{}", ticket.key));
            spinner.update_property(&[gtk::accessible::Property::Label("Moving")]);
            spinner.start();
            top.append(&spinner);
            content.set_opacity(0.6);
        } else if state.has(CAPABILITY_BOARD_MOVES) {
            let others = move_targets(view, &ticket.key);
            targets = view
                .columns
                .iter()
                .enumerate()
                .filter(|(_, c)| others.iter().any(|other| std::ptr::eq(*other, *c)))
                .map(|(at, c)| (at, c.name.clone(), c.status_ids.clone()))
                .collect();
        }
        top.append(&self.ticket_menu(board, &ticket.key, url.clone(), targets));
        content.append(&top);
        content.append(&plain(&cut(&ticket.title, 300)));
        let facts = plain(&facts(ticket));
        facts.add_css_class("caption");
        facts.add_css_class("dim-label");
        content.append(&facts);
        if let Some(id) = ticket.session_id.clone() {
            let agent = state.agents.get(&id);
            let words = agent.map_or("Agent", |a| state_label(a.state));
            let mark = small_button(
                format!("sy-ticket-agent-{}", ticket.key),
                &format!("\u{25cf} {words}"),
            );
            mark.add_css_class("flat");
            if let Some(agent) = agent {
                mark.add_css_class(state_css(agent));
            }
            mark.set_halign(gtk::Align::Start);
            let spoken = format!("Open the agent of {}: {words}", ticket.key);
            mark.update_property(&[gtk::accessible::Property::Label(&spoken)]);
            let ctx = self.ctx.clone();
            mark.connect_clicked(move |_| ctx.command(UiCommand::OpenAgent(id.clone(), None)));
            content.append(&mark);
        }
        let row = gtk::ListBoxRow::new();
        row.set_widget_name(&format!("sy-ticket-{}", ticket.key));
        row.set_child(Some(&content));
        row.set_activatable(url.is_some());
        row.set_tooltip_text(url.as_deref());
        let drag = gtk::DragSource::new();
        drag.set_actions(gdk::DragAction::COPY);
        let value = format!("{DRAG}{board}:{}", ticket.key);
        drag.connect_prepare(move |_, _, _| {
            Some(gdk::ContentProvider::for_value(&value.to_value()))
        });
        if !moving {
            row.add_controller(drag);
        }
        row
    }

    /// What can be done with a ticket, for the keyboard too.
    fn ticket_menu(
        &self,
        board: u64,
        key: &str,
        url: Option<String>,
        targets: Vec<MoveTarget>,
    ) -> gtk::MenuButton {
        let menu = gtk::MenuButton::new();
        menu.set_icon_name("view-more-symbolic");
        menu.add_css_class("flat");
        menu.set_widget_name(&format!("sy-ticket-menu-{key}"));
        let spoken = format!("Actions for {key}");
        menu.update_property(&[gtk::accessible::Property::Label(&spoken)]);
        let (weak, key) = (self.me.clone(), key.to_string());
        menu.set_create_popup_func(move |menu| {
            if menu.popover().is_none() {
                let items = menu_items(&weak, board, &key, url.clone(), &targets);
                menu.set_popover(Some(&items));
            }
        });
        menu
    }

    fn choose_repository(&self, board: u64, send: &BoardSend) {
        let state = self.ctx.controller.snapshot();
        let suggestion = send.suggestion.as_ref();
        let suggested = suggestion
            .and_then(|s| s.primary.as_ref())
            .map_or("", |p| p.path.as_str());
        let content = pref_page_box();
        let what = format!("{}: {}", send.key, cut(&send.title, 200));
        // A group reads its description as markup.
        let fields = group("", &glib::markup_escape_text(&what));
        let repo = entry_row("Repository path", suggested);
        repo.set_widget_name("sy-board-repo");
        add_folder_button(&repo, &self.root);
        fields.add(&repo);
        if let Some(picker) = crate::dialogs::repo_picker(&state, &repo) {
            // Nothing is chosen unless the suggestion is one of them.
            let at = state.repos.iter().position(|r| r.path == suggested);
            picker.set_selected(at.map_or(gtk::INVALID_LIST_POSITION, |at| at as u32));
            fields.add(&picker);
        }
        let base = entry_row("Base branch (default: the repository's)", "");
        fields.add(&base);
        content.append(&fields);
        if let Some(reason) = suggestion.map(|s| s.reason.as_str()) {
            let reason = plain(reason);
            reason.add_css_class("dim-label");
            reason.set_visible(!reason.text().is_empty());
            content.append(&reason);
        }
        let dialog = form_dialog("Choose repository", "Send to Agent", &content, 520, 420);
        dialog.primary.set_widget_name("sy-board-repo-send");
        let (weak, key) = (self.me.clone(), send.key.clone());
        let (error, closing) = (dialog.error.clone(), dialog.dialog.downgrade());
        dialog.primary.connect_clicked(move |button| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            // A second press of the same button sends nothing.
            if !button.is_sensitive() {
                return;
            }
            let path = repo.text().trim().to_string();
            if path.is_empty() {
                error.set_text("Choose a repository.");
                error.set_visible(true);
                return;
            }
            let branch = Some(base.text().trim().to_string()).filter(|b| !b.is_empty());
            button.set_sensitive(false);
            page.send(board, &key, Some(path), branch);
            if let Some(dialog) = closing.upgrade() {
                dialog.close();
            }
        });
        self.chooser.borrow().set(Some(&dialog.dialog));
        dialog.dialog.present(Some(&self.root));
    }
}

fn menu_items(
    page: &std::rc::Weak<BoardsPage>,
    board: u64,
    key: &str,
    url: Option<String>,
    targets: &[MoveTarget],
) -> gtk::Popover {
    let popover = gtk::Popover::new();
    let items = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let item = |name: String, text: &str| {
        let button = gtk::Button::with_label(text);
        button.set_widget_name(&name);
        button.add_css_class("flat");
        items.append(&button);
        button
    };
    let send = item(format!("sy-ticket-send-{key}"), "Send to Agent");
    let (weak, closing, ticket) = (page.clone(), popover.downgrade(), key.to_string());
    send.connect_clicked(move |_| {
        if let Some(popover) = closing.upgrade() {
            popover.popdown();
        }
        if let Some(page) = weak.upgrade() {
            page.send(board, &ticket, None, None);
        }
    });
    if let Some(url) = url {
        let open = item(format!("sy-ticket-open-{key}"), "Open in Jira");
        let (weak, closing) = (page.clone(), popover.downgrade());
        open.connect_clicked(move |_| {
            if let Some(popover) = closing.upgrade() {
                popover.popdown();
            }
            if let Some(page) = weak.upgrade() {
                page.open_url(&url);
            }
        });
    }
    if !targets.is_empty() {
        let heading = dim_label("Move to");
        heading.add_css_class("caption");
        items.append(&heading);
    }
    for (at, name, to) in targets {
        // Names from Jira: a button made with a label reads no markup and no mnemonic.
        let target = item(format!("sy-ticket-move-{key}-{at}"), &cut(name, 60));
        let (weak, closing) = (page.clone(), popover.downgrade());
        let (ticket, to) = (key.to_string(), to.clone());
        target.connect_clicked(move |_| {
            if let Some(popover) = closing.upgrade() {
                popover.popdown();
            }
            if let Some(page) = weak.upgrade() {
                page.move_ticket(board, &ticket, to.clone());
            }
        });
    }
    popover.set_child(Some(&items));
    popover
}

fn answered(ctx: &Rc<Ctx>, result: RpcResult<BoardSend>) {
    match result {
        Ok(BoardSend {
            state: SendState::Started,
            session_id: Some(id),
            ..
        }) => ctx.command(UiCommand::OpenAgent(id, None)),
        Ok(_) => {}
        Err(error) => ctx.toast(&error.user_message()),
    }
}
