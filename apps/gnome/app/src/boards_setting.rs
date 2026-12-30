//! "Boards" of the Jira card: which boards are on the page "Jira boards", and what "In Progress"
//! means on each. Saved with the page's Save button. Names from Jira are plain text.

use crate::connectors::plain;
use crate::ctx::{on_main, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::boards::NOT_NAMED;
use app_core::RpcResult;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

pub struct BoardsSetting {
    ctx: Rc<Ctx>,
    parent: gtk::Widget,
    group: adw::PreferencesGroup,
    head: adw::ActionRow,
    /// What the rows show and a save sends.
    chosen: RefCell<Vec<JiraBoardChoice>>,
    rows: RefCell<Vec<adw::ComboRow>>,
    dialog: RefCell<gtk::glib::WeakRef<adw::Dialog>>,
}

impl BoardsSetting {
    /// Adds the rows to `group`.
    pub fn new(
        ctx: &Rc<Ctx>,
        parent: &impl IsA<gtk::Widget>,
        group: &adw::PreferencesGroup,
        chosen: &[JiraBoardChoice],
    ) -> Rc<BoardsSetting> {
        let head = adw::ActionRow::new();
        head.set_title("Boards");
        head.set_subtitle("Shown on the page \u{201c}Jira boards\u{201d}.");
        let choose = gtk::Button::with_label("Choose boards...");
        choose.set_widget_name("sy-boards-choose");
        choose.set_valign(gtk::Align::Center);
        head.add_suffix(&choose);
        group.add(&head);
        let setting = Rc::new(BoardsSetting {
            ctx: ctx.clone(),
            parent: parent.clone().upcast(),
            group: group.clone(),
            head,
            chosen: RefCell::new(chosen.to_vec()),
            rows: RefCell::default(),
            dialog: RefCell::default(),
        });
        // The button keeps it as long as the page is there.
        let held = setting.clone();
        choose.connect_clicked(move |_| held.open_list());
        setting.draw();
        setting
    }

    pub fn chosen(&self) -> Vec<JiraBoardChoice> {
        self.chosen.borrow().clone()
    }

    pub fn set(self: &Rc<Self>, chosen: &[JiraBoardChoice]) {
        *self.chosen.borrow_mut() = chosen.to_vec();
        self.draw();
    }

    #[cfg(test)]
    pub(crate) fn dialog(&self) -> Option<adw::Dialog> {
        self.dialog.borrow().upgrade()
    }

    /// One row per chosen board: "In Progress means".
    fn draw(self: &Rc<Self>) {
        for row in self.rows.take() {
            self.group.remove(&row);
        }
        self.head.set_sensitive(true);
        for board in self.chosen() {
            let row = adw::ComboRow::new();
            row.set_use_markup(false);
            row.set_title(&format!("{}: In Progress means", board.name));
            row.set_widget_name(&format!("sy-board-meaning-{}", board.id));
            self.group.add(&row);
            self.rows.borrow_mut().push(row.clone());
            self.fill(&row, board);
        }
    }

    /// The choices of a row: what is stored at once, the board's statuses when they arrive.
    fn fill(self: &Rc<Self>, row: &adw::ComboRow, board: JiraBoardChoice) {
        let ids: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
        let filling = Rc::new(Cell::new(false));
        let show = {
            let (ids, filling, stored) = (ids.clone(), filling.clone(), board.in_progress.clone());
            move |row: &adw::ComboRow, statuses: &[BoardStatus], selected: Option<String>| {
                let mut choices = vec![(None, NOT_NAMED.to_string())];
                choices.extend(
                    statuses
                        .iter()
                        .map(|s| (Some(s.id.clone()), s.name.clone())),
                );
                // A status that is not listed stays chosen.
                if let Some(id) = stored.clone() {
                    if !statuses.iter().any(|s| s.id == id) {
                        choices.push((Some(id.clone()), format!("Status {id}")));
                    }
                }
                let at = choices.iter().position(|(id, _)| *id == selected);
                let names: Vec<&str> = choices.iter().map(|(_, name)| name.as_str()).collect();
                filling.set(true);
                *ids.borrow_mut() = choices.iter().map(|(id, _)| id.clone()).collect();
                row.set_model(Some(&string_list(&names)));
                row.set_selected(at.unwrap_or(0) as u32);
                filling.set(false);
            }
        };
        show(row, &[], board.in_progress.clone());
        let weak = Rc::downgrade(self);
        let id = board.id;
        row.connect_selected_notify(move |row| {
            let Some(setting) = weak.upgrade().filter(|_| !filling.get()) else {
                return;
            };
            let status = ids.borrow().get(row.selected() as usize).cloned().flatten();
            for board in setting
                .chosen
                .borrow_mut()
                .iter_mut()
                .filter(|b| b.id == id)
            {
                board.in_progress = status.clone();
            }
        });
        let controller = self.ctx.controller.clone();
        let (row, weak) = (row.downgrade(), Rc::downgrade(self));
        on_main(
            move |done| controller.board_statuses(id, done),
            move |result: RpcResult<Vec<BoardStatus>>| {
                let (Some(row), Some(setting)) = (row.upgrade(), weak.upgrade()) else {
                    return;
                };
                match result {
                    Ok(statuses) => {
                        let chosen = setting.chosen();
                        let board = chosen.iter().find(|b| b.id == id);
                        show(&row, &statuses, board.and_then(|b| b.in_progress.clone()));
                    }
                    // The row reads no markup.
                    Err(error) => row.set_subtitle(&error.user_message()),
                }
            },
        );
    }

    /// The searchable list of the boards the login can see, with check marks.
    fn open_list(self: &Rc<Self>) {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let search = gtk::SearchEntry::new();
        search.set_widget_name("sy-boards-search");
        search.set_placeholder_text(Some("Search boards"));
        let said = plain("Loading...");
        said.add_css_class("dim-label");
        let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
        content.append(&search);
        content.append(&list);
        content.append(&said);
        let dialog = form_dialog("Choose boards", "Done", &content, 460, 520);
        dialog.primary.set_widget_name("sy-boards-done");
        // Checked boards stay chosen while a search does not show them.
        let picked = Rc::new(RefCell::new(self.chosen()));
        let before = self.chosen();
        let asked = Rc::new(Cell::new(0u32));
        let ask: Rc<dyn Fn(&str)> = {
            let (controller, picked) = (self.ctx.controller.clone(), picked.clone());
            Rc::new(move |query: &str| {
                let ticket = asked.get() + 1;
                asked.set(ticket);
                let (controller, query) = (controller.clone(), query.to_string());
                let (asked, picked) = (asked.clone(), picked.clone());
                let (list, said) = (list.clone(), said.clone());
                let before = before.clone();
                on_main(
                    move |done| controller.available_boards(&query, done),
                    move |result: RpcResult<BoardsAvailable>| {
                        if asked.get() != ticket {
                            return;
                        }
                        clear_box(&list);
                        let found = match result {
                            Ok(found) => found,
                            Err(error) => return said.set_text(&error.user_message()),
                        };
                        said.set_text(match (found.boards.is_empty(), found.more) {
                            (_, true) => "There are more boards. Search to narrow them.",
                            (true, false) => "No boards found.",
                            (false, false) => "",
                        });
                        for board in found.boards {
                            list.append(&check(&picked, &before, board));
                        }
                    },
                );
            })
        };
        ask("");
        search.connect_search_changed(move |entry| ask(&entry.text()));
        let (weak, closing) = (Rc::downgrade(self), dialog.dialog.downgrade());
        dialog.primary.connect_clicked(move |_| {
            if let Some(setting) = weak.upgrade() {
                setting.set(&picked.borrow());
            }
            if let Some(dialog) = closing.upgrade() {
                dialog.close();
            }
        });
        self.dialog.borrow().set(Some(&dialog.dialog));
        dialog.dialog.present(Some(&self.parent));
    }
}

/// A board that is checked again keeps what "In Progress" meant when the list was opened.
fn check(
    picked: &Rc<RefCell<Vec<JiraBoardChoice>>>,
    before: &[JiraBoardChoice],
    board: BoardInfo,
) -> gtk::CheckButton {
    let in_progress = before
        .iter()
        .find(|b| b.id == board.id)
        .and_then(|b| b.in_progress.clone());
    let words = match &board.project {
        Some(project) => format!("{} ({project})", board.name),
        None => board.name.clone(),
    };
    let check = gtk::CheckButton::with_label(&words);
    check.set_widget_name(&format!("sy-board-{}", board.id));
    check.set_active(picked.borrow().iter().any(|b| b.id == board.id));
    let picked = picked.clone();
    check.connect_toggled(move |check| {
        let mut picked = picked.borrow_mut();
        picked.retain(|b| b.id != board.id);
        if check.is_active() {
            picked.push(JiraBoardChoice {
                id: board.id,
                name: board.name.clone(),
                in_progress: in_progress.clone(),
            });
        }
    });
    check
}
