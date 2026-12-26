//! What the owner changes on an item, right on its page: the buttons beside "Send to agent" and the
//! comment field below them (docs/api.md, "Changing an item"). The rules are in
//! `app_core::itemactions`; what is typed and what is on its way is kept in `Ctx`, by item. Every
//! button, list and search acts on the item it was made for.

use crate::ctx::{on_main, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::{self, Kind};
use app_core::itemactions::PeopleSearch;
use app_core::viewmodel::{item_link, safe_link_url};
use gtk::{gdk, glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

/// Asked when the typing pauses, not at every letter.
const TYPING_PAUSE: std::time::Duration = std::time::Duration::from_millis(300);

pub struct ActionsUi {
    ctx: Rc<Ctx>,
    /// Below the buttons, and never rebuilt, so that the field keeps the cursor when the item changes.
    pub writing: gtk::Box,
    blocked: gtk::Box,
    /// Said while the item stays only for the words typed on it.
    gone: gtk::Box,
    discarded: RefCell<Option<Rc<dyn Fn()>>>,
    menu_closed: RefCell<Option<Rc<dyn Fn()>>>,
    problem: gtk::Box,
    problem_text: gtk::Label,
    field: gtk::Box,
    heading: gtk::Label,
    text: gtk::TextView,
    draft: gtk::Button,
    words: gtk::Box,
    item: RefCell<Option<SourceItem>>,
    /// The buttons that send, with what each does.
    buttons: RefCell<Vec<(ItemAction, gtk::Widget)>>,
    /// The field is being filled: that is not the owner typing.
    filling: Cell<bool>,
}

fn actions_of(item: &SourceItem) -> &[ItemAction] {
    item.detail.as_ref().map_or(&[], |d| d.actions.as_slice())
}

fn takes_text(action: &ItemAction) -> bool {
    matches!(action.input, ActionInput::Text | ActionInput::OptionalText)
}

fn flat(text: &str, name: &str) -> gtk::Button {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(pango::EllipsizeMode::End);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&label);
    let button = gtk::Button::new();
    button.set_child(Some(&row));
    button.add_css_class("flat");
    button.set_widget_name(name);
    button
}

fn add_suffix(button: &gtk::Button, widget: &impl IsA<gtk::Widget>) {
    if let Some(row) = button.child().and_downcast::<gtk::Box>() {
        row.append(widget);
    }
}

fn set_content(button: &gtk::MenuButton, text: &str, busy: bool) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    if busy {
        let spinner = gtk::Spinner::new();
        spinner.set_spinning(true);
        row.append(&spinner);
    }
    let words = gtk::Label::new(Some(if busy { "Saving\u{2026}" } else { text }));
    words.set_ellipsize(pango::EllipsizeMode::End);
    words.set_max_width_chars(24);
    row.append(&words);
    row.append(&gtk::Image::from_icon_name("pan-down-symbolic"));
    button.set_child(Some(&row));
}

impl ActionsUi {
    pub fn new(ctx: Rc<Ctx>) -> Rc<ActionsUi> {
        let writing = gtk::Box::new(gtk::Orientation::Vertical, 8);
        writing.set_visible(false);
        let blocked = gtk::Box::new(gtk::Orientation::Vertical, 4);
        writing.append(&blocked);

        let problem = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        problem.set_widget_name("sy-act-problem");
        problem.add_css_class("sy-digest");
        problem.add_css_class("failed");
        problem.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
        let problem_text = label("");
        problem_text.set_wrap(true);
        problem_text.set_wrap_mode(pango::WrapMode::WordChar);
        problem_text.set_selectable(true);
        problem_text.set_hexpand(true);
        problem.append(&problem_text);
        let close = icon_button("window-close-symbolic", "Close");
        close.add_css_class("flat");
        close.set_valign(gtk::Align::Center);
        problem.append(&close);
        writing.append(&problem);
        let gone = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        gone.set_widget_name("sy-act-gone");
        gone.set_visible(false);
        let said = dim_label("No longer in the Inbox.");
        said.set_hexpand(true);
        said.set_wrap(true);
        let discard = gtk::Button::with_label("Discard my text");
        discard.set_widget_name("sy-act-discard");
        gone.append(&said);
        gone.append(&discard);
        writing.append(&gone);

        let field = gtk::Box::new(gtk::Orientation::Vertical, 8);
        field.add_css_class("sy-writing");
        let heading = dim_label("Your comment");
        heading.add_css_class("caption-heading");
        field.append(&heading);
        let text = gtk::TextView::new();
        text.set_widget_name("sy-act-text");
        text.set_wrap_mode(gtk::WrapMode::WordChar);
        text.set_top_margin(8);
        text.set_bottom_margin(8);
        text.set_left_margin(10);
        text.set_right_margin(10);
        text.set_accepts_tab(false);
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&text));
        scroller.set_min_content_height(60);
        scroller.set_max_content_height(180);
        scroller.set_propagate_natural_height(true);
        let frame = gtk::Frame::new(None);
        frame.set_child(Some(&scroller));
        field.append(&frame);
        let words = wrap_box(8, 8);
        words.set_halign(gtk::Align::End);
        let draft = gtk::Button::new();
        draft.set_widget_name("sy-act-draft");
        draft.set_tooltip_text(Some(
            "Writes a comment into the field. Nothing is sent until you send it.",
        ));
        field.append(&words);
        writing.append(&field);

        let ui = Rc::new(ActionsUi {
            ctx,
            writing,
            blocked,
            gone,
            discarded: RefCell::default(),
            menu_closed: RefCell::default(),
            problem,
            problem_text,
            field,
            heading,
            text,
            draft,
            words,
            item: RefCell::new(None),
            buttons: RefCell::default(),
            filling: Cell::new(false),
        });
        let weak = Rc::downgrade(&ui);
        ui.text.buffer().connect_changed(move |buffer| {
            let Some(ui) = weak.upgrade() else { return };
            if ui.filling.get() {
                return;
            }
            let Some(id) = ui.item_id() else { return };
            let typed = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
            ui.name_item();
            ui.ctx.actions.borrow_mut().set_text(&id, &typed);
            ui.sync();
        });
        // Ctrl+Return sends the comment or the reply.
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&ui);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let enter = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter);
            if !enter || !modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            let Some(ui) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let main = ui.item.borrow().as_ref().and_then(|item| {
                let action = actions_of(item)
                    .iter()
                    .find(|a| a.id == "comment" || a.id == "reply");
                action.map(|a| (item.id.clone(), a.clone()))
            });
            if let Some((id, action)) = main {
                ui.send(&id, &action, None);
            }
            glib::Propagation::Stop
        });
        ui.text.add_controller(keys);
        let weak = Rc::downgrade(&ui);
        ui.draft.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.ask_for_draft();
            }
        });
        let weak = Rc::downgrade(&ui);
        discard.connect_clicked(move |_| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(id) = ui.item_id() else { return };
            ui.ctx.actions.borrow_mut().set_text(&id, "");
            ui.ctx.asks.borrow_mut().discard(&id);
            ui.sync();
            let discarded = ui.discarded.borrow().clone();
            if let Some(discarded) = discarded {
                discarded();
            }
        });
        let weak = Rc::downgrade(&ui);
        close.connect_clicked(move |_| {
            let Some(ui) = weak.upgrade() else { return };
            if let Some(id) = ui.item_id() {
                ui.ctx.actions.borrow_mut().dismiss_problem(&id);
                ui.sync();
            }
        });
        ui
    }

    fn item_id(&self) -> Option<String> {
        self.item.borrow().as_ref().map(|i| i.id.clone())
    }

    fn name_item(&self) {
        if let Some(item) = self.item.borrow().as_ref() {
            let mut actions = self.ctx.actions.borrow_mut();
            actions.name_item(&item.id, &item.title);
        }
    }

    /// The item as it was last drawn.
    pub fn drawn_item(&self) -> Option<SourceItem> {
        self.item.borrow().clone()
    }

    pub fn set_gone(&self, gone: bool) {
        if self.gone.get_visible() != gone {
            self.gone.set_visible(gone);
            self.sync();
        }
    }

    pub fn connect_discarded(&self, discarded: impl Fn() + 'static) {
        *self.discarded.borrow_mut() = Some(Rc::new(discarded));
    }

    pub fn connect_menu_closed(&self, closed: impl Fn() + 'static) {
        *self.menu_closed.borrow_mut() = Some(Rc::new(closed));
    }

    /// The status or the people list is open.
    pub fn menu_open(&self) -> bool {
        self.buttons.borrow().iter().any(|(_, widget)| {
            let menu = widget.downcast_ref::<gtk::MenuButton>();
            menu.and_then(|m| m.popover())
                .is_some_and(|p| p.is_visible())
        })
    }

    fn watch(self: &Rc<Self>, popover: &gtk::Popover) {
        let weak = Rc::downgrade(self);
        popover.connect_closed(move |_| {
            let closed = weak
                .upgrade()
                .and_then(|ui| ui.menu_closed.borrow().clone());
            if let Some(closed) = closed {
                // Not from inside the popover that may go with the redraw.
                glib::idle_add_local_once(move || closed());
            }
        });
    }

    /// The field lets go of the keyboard: what is typed next is not meant for another item.
    pub fn keyboard_away(&self) {
        if self.text.is_focus() {
            if let Some(root) = self.text.root() {
                root.set_focus(None::<&gtk::Widget>);
            }
        }
    }

    /// A button that sends `action` to the item it was made for.
    fn button(self: &Rc<Self>, id: &str, action: &ItemAction) -> gtk::Button {
        let button = gtk::Button::with_label(&action.label);
        button.set_widget_name(&format!("sy-act-{}", action.id));
        let (weak, id, action) = (Rc::downgrade(self), id.to_string(), action.clone());
        button.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.send(&id, &action, None);
            }
        });
        button
    }

    /// Takes the item of the page and answers the buttons that go into its row.
    pub fn show(self: &Rc<Self>, item: &SourceItem) -> Vec<gtk::Widget> {
        *self.item.borrow_mut() = Some(item.clone());
        self.buttons.borrow_mut().clear();
        let mut row = vec![];
        for action in actions_of(item) {
            let widget: gtk::Widget = match action.input {
                ActionInput::Choice => self.choice(item, action).upcast(),
                ActionInput::Person => self.person(&item.id, action).upcast(),
                ActionInput::None => self.button(&item.id, action).upcast(),
                // In the writing box; one this version does not know is left out.
                ActionInput::Text | ActionInput::OptionalText | ActionInput::Unknown => continue,
            };
            if let Some(reason) = &action.blocked {
                widget.set_tooltip_text(Some(reason));
            }
            self.buttons
                .borrow_mut()
                .push((action.clone(), widget.clone()));
            row.push(widget);
        }
        self.build_writing(item);
        self.sync();
        row
    }

    fn build_writing(self: &Rc<Self>, item: &SourceItem) {
        let actions = actions_of(item);
        clear_box(&self.blocked);
        let mut reasons: Vec<&str> = actions
            .iter()
            .filter_map(|a| a.blocked.as_deref())
            .collect();
        reasons.sort_unstable();
        reasons.dedup();
        for reason in &reasons {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            line.append(&gtk::Image::from_icon_name("changes-prevent-symbolic"));
            let text = dim_label(reason);
            text.set_wrap(true);
            text.set_wrap_mode(pango::WrapMode::WordChar);
            text.set_selectable(true);
            line.append(&text);
            self.blocked.append(&line);
        }
        self.heading.set_text(match item.source {
            SourceKind::Slack => "Your reply",
            _ => "Your comment",
        });
        self.text
            .update_property(&[gtk::accessible::Property::Label(&self.heading.text())]);
        // The draft button stays; the ones that send are made for this item.
        while let Some(child) = self.words.first_child() {
            self.words.remove(&child);
        }
        let writes: Vec<&ItemAction> = actions.iter().filter(|a| takes_text(a)).collect();
        self.field.set_visible(!writes.is_empty());
        self.words.append(&self.draft);
        for action in writes {
            let button = self.button(&item.id, action);
            if action.id == "comment" || action.id == "reply" {
                button.add_css_class("suggested-action");
            }
            button.set_tooltip_text(action.blocked.as_deref());
            self.words.append(&button);
            self.buttons
                .borrow_mut()
                .push((action.clone(), button.upcast()));
        }
    }

    /// What can be pressed now, and what the field and the lines say.
    pub fn sync(&self) {
        let Some(item) = self.item.borrow().clone() else {
            return;
        };
        let state = self.ctx.controller.snapshot();
        let connected = state.is_connected();
        let buttons = self.buttons.borrow().clone();
        let (text, sending, drafting, problem, can) = {
            let model = self.ctx.actions.borrow();
            let can: Vec<bool> = buttons
                .iter()
                .map(|(action, _)| connected && model.can_send(&item.id, action))
                .collect();
            (
                model.text(&item.id).to_string(),
                model.sending(&item.id).map(str::to_string),
                model.is_drafting(&item.id),
                model.problem(&item.id).map(str::to_string),
                can,
            )
        };
        for ((action, widget), can) in buttons.iter().zip(can) {
            widget.set_sensitive(can);
            let busy = sending.as_deref() == Some(action.id.as_str());
            if let Some(menu) = widget.downcast_ref::<gtk::MenuButton>() {
                set_content(menu, &menu_label(&item, action), busy);
            } else if let Some(button) = widget.downcast_ref::<gtk::Button>() {
                button.set_label(if busy {
                    "Saving\u{2026}"
                } else {
                    &action.label
                });
            }
        }
        // Core asks another agent when the default one takes no such question.
        let default = state.default_agent();
        let drafter = match agent_kinds::can(default, "short_questions") && default != Kind::CLAUDE
        {
            true => agent_kinds::name(default),
            false => "Claude",
        };
        self.draft.set_label(&match drafting {
            true => "Drafting\u{2026}".to_string(),
            false => format!("Draft with {drafter}"),
        });
        self.draft
            .set_sensitive(connected && !drafting && sending.is_none());
        let buffer = self.text.buffer();
        if buffer.text(&buffer.start_iter(), &buffer.end_iter(), true) != text.as_str() {
            self.filling.set(true);
            buffer.set_text(&text);
            self.filling.set(false);
        }
        self.problem.set_visible(problem.is_some());
        self.problem_text.set_text(problem.as_deref().unwrap_or(""));
        self.writing.set_visible(
            problem.is_some()
                || self.gone.get_visible()
                || self.field.get_visible()
                || self.blocked.first_child().is_some(),
        );
    }

    fn send(self: &Rc<Self>, id: &str, action: &ItemAction, chosen: Option<&str>) {
        if !self.ctx.controller.snapshot().is_connected() {
            return;
        }
        let sent = self.ctx.actions.borrow_mut().begin_send(id, action, chosen);
        let Some(sent) = sent else { return };
        self.sync();
        let (controller, out) = (self.ctx.controller.clone(), sent.clone());
        let (ctx, weak) = (self.ctx.clone(), Rc::downgrade(self));
        on_main(
            move |done| controller.act_item(&out, done),
            move |result: app_core::RpcResult<()>| {
                ctx.actions
                    .borrow_mut()
                    .sent(&sent, result.as_ref().map(|_| ()));
                if let Some(ui) = weak.upgrade() {
                    ui.sync();
                }
            },
        );
    }

    fn ask_for_draft(self: &Rc<Self>) {
        let Some(id) = self.item_id() else { return };
        self.name_item();
        if !self.ctx.actions.borrow_mut().begin_draft(&id) {
            return;
        }
        self.sync();
        let (controller, asked) = (self.ctx.controller.clone(), id.clone());
        let (ctx, weak) = (self.ctx.clone(), Rc::downgrade(self));
        on_main(
            move |done| controller.draft_comment(&asked, done),
            move |result: app_core::RpcResult<CommentDraft>| {
                ctx.actions
                    .borrow_mut()
                    .drafted(&id, result.as_ref().map(|d| d.text.as_str()));
                if let Some(ui) = weak.upgrade() {
                    ui.sync();
                }
            },
        );
    }

    /// The status of a ticket: the button says what it is now, the list what it can become.
    fn choice(self: &Rc<Self>, item: &SourceItem, action: &ItemAction) -> gtk::MenuButton {
        let button = gtk::MenuButton::new();
        button.set_widget_name(&format!("sy-act-{}", action.id));
        button.add_css_class("sy-status");
        let current = menu_label(item, action);
        button.update_property(&[gtk::accessible::Property::Label(&format!(
            "{}: {current}",
            action.label
        ))]);
        let popover = gtk::Popover::new();
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        list.set_width_request(230);
        let state = self.ctx.controller.snapshot();
        let jira_base = state
            .settings
            .as_ref()
            .map(|s| s.jira_base_url.clone())
            .unwrap_or_default();
        for option in &action.options {
            let chosen = option.label.eq_ignore_ascii_case(&current);
            let row = flat(&option.label, &format!("sy-option-{}", option.value));
            if option.url.is_some() {
                let name = item_link(item, state.settings.as_ref())
                    .map_or("Open in the browser".to_string(), |link| link.label);
                let opens = dim_label(&name);
                opens.add_css_class("caption");
                add_suffix(&row, &opens);
                add_suffix(
                    &row,
                    &gtk::Image::from_icon_name("adw-external-link-symbolic"),
                );
            }
            if chosen {
                add_suffix(&row, &gtk::Image::from_icon_name("object-select-symbolic"));
            }
            let (weak, popover_weak) = (Rc::downgrade(self), popover.downgrade());
            let (id, action, option, source, base) = (
                item.id.clone(),
                action.clone(),
                option.clone(),
                item.source,
                jira_base.clone(),
            );
            row.connect_clicked(move |_| {
                if let Some(popover) = popover_weak.upgrade() {
                    popover.popdown();
                }
                match &option.url {
                    Some(url) if safe_link_url(url, Some(source), &base) => open_uri(url),
                    Some(_) => {}
                    None if chosen => {}
                    None => {
                        if let Some(ui) = weak.upgrade() {
                            ui.send(&id, &action, Some(&option.value));
                        }
                    }
                }
            });
            list.append(&row);
        }
        popover.set_child(Some(&list));
        self.watch(&popover);
        button.set_popover(Some(&popover));
        set_content(&button, &current, false);
        button
    }

    /// Me, nobody, or somebody found by name.
    fn person(self: &Rc<Self>, id: &str, action: &ItemAction) -> gtk::MenuButton {
        let button = gtk::MenuButton::new();
        button.set_widget_name(&format!("sy-act-{}", action.id));
        set_content(&button, &action.label, false);
        let popover = gtk::Popover::new();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
        column.set_width_request(240);
        let pick: Rc<dyn Fn(&str)> = {
            let (weak, popover) = (Rc::downgrade(self), popover.downgrade());
            let (id, action) = (id.to_string(), action.clone());
            Rc::new(move |value: &str| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
                if let Some(ui) = weak.upgrade() {
                    ui.send(&id, &action, Some(value));
                }
            })
        };
        for option in &action.options {
            let row = flat(&option.label, &format!("sy-option-{}", option.value));
            let (pick, value) = (pick.clone(), option.value.clone());
            row.connect_clicked(move |_| pick(&value));
            column.append(&row);
        }
        column.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let entry = gtk::SearchEntry::new();
        entry.set_widget_name("sy-person-search");
        entry.set_placeholder_text(Some("Search by name"));
        // Its own delay would hold back the change that takes the old results away.
        entry.set_search_delay(0);
        column.append(&entry);
        let results = gtk::Box::new(gtk::Orientation::Vertical, 2);
        results.set_widget_name("sy-people");
        column.append(&results);

        let search = Rc::new(RefCell::new(PeopleSearch::default()));
        let render: Rc<dyn Fn()> = {
            let (search, results, pick) = (search.clone(), results.downgrade(), pick.clone());
            Rc::new(move || {
                let Some(results) = results.upgrade() else {
                    return;
                };
                let people = search.borrow().shown().to_vec();
                clear_box(&results);
                for person in people {
                    let row = flat(&person.name, "sy-person");
                    let (pick, id) = (pick.clone(), person.id.clone());
                    row.connect_clicked(move |_| pick(&id));
                    results.append(&row);
                }
            })
        };
        let weak = Rc::downgrade(self);
        let of = id.to_string();
        entry.connect_changed({
            let (search, render) = (search.clone(), render.clone());
            move |entry| {
                search.borrow_mut().set_query(&entry.text());
                render();
                let asked = search.borrow().asks();
                let Some(asked) = asked else { return };
                let (entry, search, render, weak, id) = (
                    entry.downgrade(),
                    search.clone(),
                    render.clone(),
                    weak.clone(),
                    of.clone(),
                );
                glib::timeout_add_local_once(TYPING_PAUSE, move || {
                    let Some(entry) = entry.upgrade() else { return };
                    if entry.text().trim() != asked {
                        return;
                    }
                    let Some(ui) = weak.upgrade() else { return };
                    let (controller, ctx) = (ui.ctx.controller.clone(), ui.ctx.clone());
                    let (of, query) = (id.clone(), asked.clone());
                    on_main(
                        move |done| controller.people(&of, &query, done),
                        move |result: app_core::RpcResult<Vec<Person>>| {
                            match result {
                                Ok(people) => search.borrow_mut().answered(&asked, people),
                                Err(e) => ctx.actions.borrow_mut().people_failed(&id, &e),
                            }
                            render();
                            if let Some(ui) = weak.upgrade() {
                                ui.sync();
                            }
                        },
                    );
                });
            }
        });
        entry.connect_activate({
            let (search, pick) = (search.clone(), pick.clone());
            move |_| {
                let first = search.borrow().shown().first().map(|p| p.id.clone());
                if let Some(first) = first {
                    pick(&first);
                }
            }
        });
        popover.set_child(Some(&column));
        self.watch(&popover);
        popover.connect_show(move |_| {
            entry.grab_focus();
        });
        button.set_popover(Some(&popover));
        button
    }
}

/// What a button that opens a list says: a status says what the item is now.
fn menu_label(item: &SourceItem, action: &ItemAction) -> String {
    if action.input != ActionInput::Choice {
        return action.label.clone();
    }
    let chip = item.detail.as_ref().and_then(|d| d.chips.first());
    let current = chip.map_or(item.status.as_str(), |c| c.text.as_str());
    match current.is_empty() {
        true => action.label.clone(),
        false => current.to_string(),
    }
}
