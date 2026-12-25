//! The "Files" panel: which files the agent read, changed and never opened.

use crate::ctx::{Ctx, UiCommand};
use crate::insight_ui::{button, buttons, column, copy, text, while_shown};
use crate::util::{splice_rows, FolderOpener};
use adw::prelude::*;
use app_core::files_seen::{self, FileRow, FilesKey, List, AGAINST};
use app_core::state::AppState;
use chrono::Utc;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub struct FilesTab {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    search: gtk::SearchEntry,
    heads: Vec<gtk::ToggleButton>,
    against: gtk::DropDown,
    note: gtk::Label,
    status: gtk::Label,
    store: gtk::gio::ListStore,
    list: Cell<List>,
    key: RefCell<Option<FilesKey>>,
    shown: Cell<bool>,
    /// The counts of the session when the files were last read.
    seen: Cell<Option<Option<(u32, u32)>>>,
}

impl FilesTab {
    pub fn new(ctx: Rc<Ctx>) -> Rc<FilesTab> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.set_widget_name("sy-files");
        let top = gtk::Box::new(gtk::Orientation::Vertical, 6);
        top.set_margin_start(12);
        top.set_margin_end(12);
        top.set_margin_top(8);
        let search = gtk::SearchEntry::new();
        search.set_widget_name("sy-files-search");
        search.set_placeholder_text(Some("Did it open a file?"));
        search.set_width_chars(1);
        top.append(&search);
        let tabs = crate::util::wrap_box(4, 4);
        let heads: Vec<gtk::ToggleButton> = List::ALL
            .iter()
            .enumerate()
            .map(|(at, _)| {
                let head = gtk::ToggleButton::new();
                head.add_css_class("flat");
                head.set_widget_name(&format!("sy-files-list-{at}"));
                tabs.append(&head);
                head
            })
            .collect();
        heads[0].set_active(true);
        top.append(&tabs);
        let choices: Vec<&str> = AGAINST.iter().map(|a| a.1).collect();
        let against = gtk::DropDown::from_strings(&choices);
        against.set_widget_name("sy-files-against");
        against.set_halign(gtk::Align::Start);
        against.set_visible(false);
        top.append(&against);
        let note = text("", "caption dim-label");
        top.append(&note);
        let status = text("", "dim-label");
        top.append(&status);
        root.append(&top);

        let store = gtk::gio::ListStore::new::<glib::BoxedAnyObject>();
        let folder_ctx = Rc::downgrade(&ctx);
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(row) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let row = row.borrow::<FileRow>().clone();
            item.set_child(Some(&file_row(&folder_ctx, &row)));
        });
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let list = gtk::ListView::new(Some(selection), Some(factory));
        list.set_widget_name("sy-files-rows");
        root.append(&crate::util::scrolled(&list));

        let tab = Rc::new(FilesTab {
            root,
            ctx: ctx.clone(),
            search,
            heads,
            against,
            note,
            status,
            store,
            list: Cell::default(),
            key: RefCell::default(),
            shown: Cell::new(false),
            seen: Cell::default(),
        });
        for (at, (list, head)) in List::ALL.into_iter().zip(&tab.heads).enumerate() {
            head.set_group((at > 0).then(|| &tab.heads[0]));
            let weak = Rc::downgrade(&tab);
            head.connect_toggled(move |head| {
                if let Some(tab) = weak.upgrade().filter(|_| head.is_active()) {
                    tab.list.set(list);
                    tab.render(&tab.ctx.controller.snapshot());
                }
            });
        }
        let weak = Rc::downgrade(&tab);
        tab.search.connect_search_changed(move |search| {
            let query = search.text().trim().to_string();
            if let Some(tab) = weak.upgrade() {
                tab.change(|key| key.query = query);
            }
        });
        let weak = Rc::downgrade(&tab);
        tab.against.connect_selected_notify(move |choice| {
            let against = AGAINST.get(choice.selected() as usize).map(|a| a.0);
            if let (Some(tab), Some(against)) = (weak.upgrade(), against) {
                tab.change(|key| key.against = against);
            }
        });
        let weak = Rc::downgrade(&tab);
        while_shown(
            &tab.root,
            &ctx,
            move |controller, shown| {
                if let Some(tab) = weak.upgrade() {
                    tab.shown.set(shown);
                    // No filter without its words on screen: closing clears the search.
                    if !shown {
                        if let Some(key) = tab.key.borrow_mut().as_mut() {
                            key.query.clear();
                        }
                        tab.search.set_text("");
                        tab.seen.set(None);
                    }
                    let key = tab.key.borrow().clone().filter(|_| shown);
                    controller.show_files(key);
                }
            },
            None,
        );
        tab
    }

    pub fn set_agent(&self, id: &str) {
        self.key.replace(Some(FilesKey::new(id)));
        self.seen.set(None);
        splice_rows::<FileRow>(&self.store, vec![]);
        self.search.set_text("");
        self.against.set_selected(0);
        self.heads[0].set_active(true);
    }

    fn change(&self, edit: impl FnOnce(&mut FilesKey)) {
        let key = {
            let mut key = self.key.borrow_mut();
            let Some(key) = key.as_mut() else { return };
            let before = key.clone();
            edit(key);
            if *key == before {
                return;
            }
            key.clone()
        };
        if self.shown.get() {
            self.ctx.controller.show_files(Some(key));
        }
    }

    pub fn refresh(&self, state: &AppState) {
        if !self.shown.get() {
            return;
        }
        let Some(key) = self.key.borrow().clone() else {
            return;
        };
        // The agent touched another file.
        let counts = state
            .agents
            .get(&key.id)
            .and_then(|s| s.files.as_ref())
            .map(|f| (f.read, f.changed));
        // Kept until there is a list: a change while the first is on its way is read after it.
        match self.seen.get() {
            None => self.seen.set(Some(counts)),
            Some(before) if before != counts && state.insight.files.value.is_some() => {
                self.seen.set(Some(counts));
                self.ctx.controller.load_files();
            }
            Some(_) => {}
        }
        self.render(state);
    }

    fn render(&self, state: &AppState) {
        let part = &state.insight.files;
        let Some(key) = self.key.borrow().clone() else {
            return;
        };
        let list = self.list.get();
        self.against.set_visible(list == List::Never);
        if let Some(error) = &part.error {
            self.status.set_text(error);
            self.status.set_visible(true);
            return;
        }
        // What is shown stays until the answer to what was asked is there.
        let Some(files) = part
            .value
            .as_ref()
            .filter(|_| part.of().is_some_and(|k| k.id == key.id))
        else {
            self.status.set_text("Reading the files\u{2026}");
            self.status.set_visible(true);
            return;
        };
        for (head, label) in self.heads.iter().zip(files_seen::counts(files)) {
            head.set_label(&label);
        }
        self.note.set_text(&files_seen::note(files, list));
        let agent = state.agents.get(&key.id);
        let folder = agent.map_or("", |s| s.path.as_str());
        let mut rows = files_seen::rows(files, list, folder, Utc::now());
        let open = agent.is_some_and(|s| files_seen::can_open(&s.host, folder));
        for row in &mut rows {
            row.open = open;
        }
        let none = match (key.query.is_empty(), list) {
            _ if !rows.is_empty() => String::new(),
            (_, List::Read) if !files.reads_known => String::new(),
            (true, _) => "No file.".into(),
            (false, _) => "Not in this list.".into(),
        };
        self.status.set_visible(!none.is_empty());
        self.status.set_text(&none);
        splice_rows(&self.store, rows);
    }
}

fn file_row(ctx: &std::rc::Weak<Ctx>, row: &FileRow) -> gtk::Box {
    let path = text(
        &row.shown,
        if row.outside {
            "monospace dim-label"
        } else {
            "monospace"
        },
    );
    path.set_tooltip_text(Some(&row.shown));
    let line = column(2, [path.upcast()]);
    line.set_margin_top(4);
    line.set_margin_bottom(4);
    line.set_margin_start(6);
    line.set_margin_end(6);
    if !row.facts.is_empty() {
        line.append(&text(&row.facts, "caption dim-label"));
    }
    let full = row.full.clone();
    let open = button("Open", "sy-file-open", move |b| {
        let window = b.root().and_downcast::<gtk::Window>();
        FolderOpener::detect().open(std::path::Path::new(&full), window.as_ref());
    });
    let full = row.full.clone();
    let copy_path = button("Copy path", "sy-file-copy", move |b| copy(b, &full));
    let mut actions = vec![];
    let logs = ctx
        .upgrade()
        .is_some_and(|ctx| app_core::logs::supported(&ctx.controller.snapshot().capabilities));
    if row.open {
        actions.push(open);
    }
    // In the reader for big logs: a file of this computer, or of the agent's host.
    let host = ctx.upgrade().and_then(|ctx| {
        let state = ctx.controller.snapshot();
        let agent = state.insight.files.of().map(|k| k.id.clone())?;
        let host = state.agents.get(&agent)?.host.clone();
        app_core::otherhosts::elsewhere(&host).then_some(host)
    });
    if logs && (row.open || host.is_some()) {
        let (ctx, full) = (ctx.clone(), row.full.clone());
        actions.push(button("Read", "sy-file-read", move |_| {
            if let Some(ctx) = ctx.upgrade() {
                ctx.command(UiCommand::ReadLog(full.clone(), host.clone()));
            }
        }));
    }
    actions.push(copy_path);
    if let Some(sentence) = row.tell.clone() {
        let ctx = ctx.clone();
        actions.push(button("Tell the agent", "sy-file-tell", move |_| {
            if let Some(ctx) = ctx.upgrade() {
                tell(&ctx, &sentence);
            }
        }));
    }
    line.append(&buttons(actions));
    line
}

/// Puts the sentence into the field above the terminal; the owner sends it.
fn tell(ctx: &Rc<Ctx>, sentence: &str) {
    let state = ctx.controller.snapshot();
    let Some(id) = state.insight.files.of().map(|k| k.id.clone()) else {
        return;
    };
    let key = format!("files:{id}");
    {
        let mut tells = ctx.tells.borrow_mut();
        let words = match tells.draft(&key) {
            Some(before) if before.lines().any(|line| line == sentence) => before.to_string(),
            Some(before) => format!("{before}\n{sentence}"),
            None => sentence.to_string(),
        };
        tells.set(&key, &words, "");
    }
    ctx.tell_focus.replace(Some(key));
    ctx.command(UiCommand::Refresh);
}
