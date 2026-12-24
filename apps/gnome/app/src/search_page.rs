//! "Search old work": the Claude Code and Codex conversations of this computer, and one of them
//! read at its matches. The results stay while a conversation is read, so "Results" comes back to
//! the same place. A conversation of thousands of messages is a list whose rows are made on demand.

use crate::ctx::{Ctx, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::markdown::is_rtl;
use app_core::pulls::cut;
use app_core::search::{self, Period, Row, Search, Step};
use app_core::state::AppState;
use app_core::viewmodel::agent_kind_label;
use app_core::RpcError;
use chrono::{Local, Utc};
use gtk::{gdk, gio, glib, pango};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use switchyard_proto::*;

/// Typing pauses this long before a search.
const PAUSE: Duration = Duration::from_millis(250);

const AGENTS: [(&str, Option<AgentKind>); 3] = [
    ("Claude and Codex", None),
    ("Claude Code", Some(AgentKind::Claude)),
    ("Codex", Some(AgentKind::Codex)),
];

/// A row of a conversation as it is drawn: whether it is of the current match.
type Read = (Row, bool);

pub struct SearchPage {
    pub root: gtk::Stack,
    ctx: Rc<Ctx>,
    model: RefCell<Search>,
    pause: Cell<Duration>,
    /// Of the list: the fields.
    words: gtk::SearchEntry,
    project: gtk::DropDown,
    computer: gtk::DropDown,
    /// The values behind the entries of `project` and `computer`.
    projects: RefCell<Vec<String>>,
    computers: RefCell<Vec<String>>,
    filling: Cell<bool>,
    spinner: gtk::Spinner,
    results: gtk::Box,
    results_sig: Cell<u64>,
    index_bar: gtk::ProgressBar,
    index_line: gtk::Label,
    /// Why a conversation could not be continued.
    refused: RefCell<Option<String>>,
    continuing: Cell<bool>,
    indexing: Cell<bool>,
    asked_status: Cell<bool>,
    confirmation: RefCell<Option<adw::AlertDialog>>,
    /// Of the reader.
    head: gtk::Box,
    head_sig: Cell<u64>,
    store: gio::ListStore,
    list: gtk::ListView,
}

fn button(name: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_widget_name(name);
    button.set_valign(gtk::Align::Center);
    button
}

/// Text from outside, wrapped, from the side its own letters start.
fn text(value: &str, css: &[&str]) -> gtk::Label {
    let value = &cut(value, 1_200);
    let label = label(value);
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_hexpand(true);
    direct(&label, is_rtl(value));
    for class in css {
        label.add_css_class(class);
    }
    label
}

fn direct(widget: &impl IsA<gtk::Widget>, rtl: bool) {
    widget.set_direction(if rtl {
        gtk::TextDirection::Rtl
    } else {
        gtk::TextDirection::Ltr
    });
}

/// Outside text with the searched words marked.
fn marked(spans: &[TextSpan], css: &[&str]) -> gtk::Label {
    let plain: String = spans.iter().map(|s| s.text.as_str()).collect();
    let label = text("", css);
    label.set_markup(search::markup(spans).trim_end_matches('\n'));
    direct(&label, is_rtl(&plain));
    label
}

/// Moves the part of a message with a searched word near the top of the list.
fn bring_up(list: &gtk::ListView, name: &str) {
    fn find(widget: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
        let marked = |w: &gtk::Widget| {
            let mut child = w.first_child();
            while let Some(inner) = child {
                if inner
                    .downcast_ref::<gtk::Label>()
                    .is_some_and(|l| l.uses_markup() && l.label().contains("<b>"))
                {
                    return true;
                }
                child = inner.next_sibling();
            }
            false
        };
        if widget.widget_name() == name && marked(widget) {
            return Some(widget.clone());
        }
        let mut child = widget.first_child();
        while let Some(inner) = child {
            if let Some(found) = find(&inner, name) {
                return Some(found);
            }
            child = inner.next_sibling();
        }
        None
    }
    let row = find(list.upcast_ref(), name);
    let at = row.and_then(|row| row.compute_bounds(list));
    if let (Some(at), Some(adjustment)) = (at, list.vadjustment()) {
        adjustment.set_value(adjustment.value() + f64::from(at.y()) - 80.0);
    }
}

/// Asks before the index is deleted; it is built again.
pub fn confirm_rebuild(
    parent: &impl IsA<gtk::Widget>,
    confirmed: impl Fn() + 'static,
) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(
        Some("Delete the search index?"),
        Some(
            "It is built again from the conversations on this computer, which are not changed. \
             Until then, search finds less.",
        ),
    );
    dialog.add_responses(&[("cancel", "Cancel"), ("confirm", "Delete and build again")]);
    dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    dialog.connect_response(None, move |_, response| {
        if response == "confirm" {
            confirmed();
        }
    });
    dialog.present(Some(parent));
    dialog
}

fn why(error: &RpcError) -> String {
    match error {
        RpcError::Rpc { message, .. } => message.clone(),
        other => other.user_message(),
    }
}

impl SearchPage {
    pub fn new(ctx: Rc<Ctx>) -> Rc<SearchPage> {
        let root = gtk::Stack::new();
        root.add_named(
            &adw::StatusPage::builder()
                .icon_name("system-search-symbolic")
                .title("Search needs a newer Core")
                .build(),
            Some("old"),
        );

        // The list.
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let top = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let words = gtk::SearchEntry::new();
        words.set_widget_name("sy-search-words");
        words.set_placeholder_text(Some("Words that were said"));
        words.set_hexpand(true);
        line.append(&words);
        let spinner = gtk::Spinner::new();
        line.append(&spinner);
        top.append(&line);
        let filters = wrap_box(8, 8);
        let dropdown = |name: &str, items: &[&str]| {
            let dropdown = gtk::DropDown::from_strings(items);
            dropdown.set_widget_name(name);
            filters.append(&dropdown);
            dropdown
        };
        let project = dropdown("sy-search-project", &["All projects"]);
        let agent = dropdown("sy-search-agent", &AGENTS.map(|a| a.0));
        let computer = dropdown("sy-search-host", &["Any computer"]);
        computer.set_visible(false);
        let period = dropdown("sy-search-period", &Period::ALL.map(Period::label));
        let output = gtk::CheckButton::with_label("Also in commands and output");
        output.set_widget_name("sy-search-output");
        filters.append(&output);
        top.append(&filters);
        page.append(&clamped(&top, 860));
        page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let results = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let scroll = scrolled(&clamped(&results, 860));
        scroll.set_widget_name("sy-search-results");
        page.append(&scroll);
        page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        bottom.add_css_class("sy-search-index");
        let index_bar = gtk::ProgressBar::new();
        index_bar.set_valign(gtk::Align::Center);
        index_bar.set_visible(false);
        bottom.append(&index_bar);
        let index_line = dim_label("");
        index_line.add_css_class("caption");
        index_line.set_hexpand(true);
        index_line.set_ellipsize(pango::EllipsizeMode::End);
        bottom.append(&index_line);
        let delete = button("sy-search-delete", "Delete the index...");
        delete.add_css_class("flat");
        bottom.append(&delete);
        page.append(&bottom);
        root.add_named(&page, Some("list"));

        // The reader.
        let reader = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let head = gtk::Box::new(gtk::Orientation::Vertical, 6);
        reader.append(&clamped(&head, 860));
        reader.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        let list = gtk::ListView::new(
            Some(gtk::NoSelection::new(Some(store.clone()))),
            Some(factory.clone()),
        );
        list.add_css_class("sy-conversation");
        let column = adw::ClampScrollable::new();
        column.set_maximum_size(860);
        column.set_tightening_threshold(760);
        column.set_child(Some(&list));
        reader.append(&scrolled(&column));
        root.add_named(&reader, Some("read"));
        root.set_visible_child_name("list");

        let this = Rc::new(SearchPage {
            root,
            ctx,
            model: RefCell::default(),
            pause: Cell::new(PAUSE),
            words,
            project,
            computer,
            projects: RefCell::default(),
            computers: RefCell::default(),
            filling: Cell::new(false),
            spinner,
            results,
            results_sig: Cell::new(0),
            index_bar,
            index_line,
            refused: RefCell::default(),
            continuing: Cell::new(false),
            indexing: Cell::new(false),
            asked_status: Cell::new(false),
            confirmation: RefCell::default(),
            head,
            head_sig: Cell::new(0),
            store,
            list,
        });

        factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            item.set_activatable(false);
            item.set_focusable(false);
            item.set_child(Some(&gtk::Box::new(gtk::Orientation::Vertical, 0)));
        });
        let weak = Rc::downgrade(&this);
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            let holder = item.child().and_downcast::<gtk::Box>().expect("its box");
            let row = item.item().and_downcast::<glib::BoxedAnyObject>();
            if let (Some(this), Some(row)) = (weak.upgrade(), row) {
                clear_box(&holder);
                this.draw_message(&holder, &row.borrow::<Read>());
            }
        });
        factory.connect_unbind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            if let Some(holder) = item.child().and_downcast::<gtk::Box>() {
                clear_box(&holder);
            }
        });

        // One handler for each field: it writes the field into the model and searches.
        let weak = Rc::downgrade(&this);
        let changed = move |set: &dyn Fn(&SearchPage, &mut Search)| {
            if let Some(this) = weak.upgrade() {
                if !this.filling.get() {
                    set(&this, &mut this.model.borrow_mut());
                    this.search();
                }
            }
        };
        let changed = Rc::new(changed);
        let on = changed.clone();
        this.words.connect_changed(move |entry| {
            let words = entry.text().to_string();
            on(&|_, model| model.words = words.clone());
        });
        let on = changed.clone();
        this.project.connect_selected_notify(move |dropdown| {
            let at = dropdown.selected() as usize;
            on(&|page, model| {
                model.project = at
                    .checked_sub(1)
                    .and_then(|i| page.projects.borrow().get(i).cloned());
            });
        });
        let on = changed.clone();
        agent.connect_selected_notify(move |dropdown| {
            let at = dropdown.selected() as usize;
            on(&|_, model| model.agent = AGENTS.get(at).and_then(|a| a.1));
        });
        let on = changed.clone();
        this.computer.connect_selected_notify(move |dropdown| {
            let at = dropdown.selected() as usize;
            on(&|page, model| {
                model.host = at
                    .checked_sub(1)
                    .and_then(|i| page.computers.borrow().get(i).cloned());
            });
        });
        let on = changed.clone();
        period.connect_selected_notify(move |dropdown| {
            let at = dropdown.selected() as usize;
            on(&|_, model| model.period = Period::ALL.get(at).copied().unwrap_or_default());
        });
        output.connect_toggled(move |check| {
            let on = check.is_active();
            changed(&|_, model| model.in_output = on);
        });

        let weak = Rc::downgrade(&this);
        delete.connect_clicked(move |_| {
            let Some(this) = weak.upgrade() else { return };
            let weak = Rc::downgrade(&this);
            let dialog = confirm_rebuild(&this.root, move || {
                if let Some(this) = weak.upgrade() {
                    this.rebuild();
                }
            });
            *this.confirmation.borrow_mut() = Some(dialog);
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&this);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(this) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
            match key {
                gdk::Key::Escape => this.back(),
                gdk::Key::g if control => this.step(1),
                gdk::Key::G if control => this.step(-1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        reader.add_controller(keys);
        this.draw_results();
        this
    }

    #[cfg(test)]
    pub fn set_pause(&self, pause: Duration) {
        self.pause.set(pause);
    }

    #[cfg(test)]
    pub fn confirmation(&self) -> Option<adw::AlertDialog> {
        self.confirmation.borrow().clone()
    }

    /// The keyboard goes to the words.
    pub fn focus_words(&self) {
        if self.root.visible_child_name().as_deref() == Some("list") {
            self.words.grab_focus();
        }
    }

    /// For screenshots: searches, and reads the conversation of `key` at its hit.
    pub fn show_for_screen(self: &Rc<Self>, words: &str, key: Option<&str>) {
        self.words.set_text(words);
        let Some(key) = key.map(str::to_string) else {
            return;
        };
        let this = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            let at = this
                .model
                .borrow()
                .results()
                .and_then(|r| r.hits.iter().find(|h| h.key == key))
                .map(|h| h.message);
            this.read(&key, at.unwrap_or(0));
        });
    }

    /// Follows what Core said of itself and of the index. Called whether the page shows or not.
    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        let shown = self.root.is_mapped();
        if !search::supported(&state.capabilities) {
            if state.loaded_once {
                self.root.set_visible_child_name("old");
            }
            return;
        }
        if self.root.visible_child_name().as_deref() == Some("old") {
            self.root.set_visible_child_name("list");
        }
        if shown && !self.asked_status.replace(true) {
            self.ask_status();
        }
        self.fill_computers(state);
        let agents = state.agents.keys().cloned().collect();
        let removed = state.loaded_once && self.model.borrow_mut().agents(agents);
        if removed {
            self.draw_results();
            self.draw_head();
        }
        let Some(status) = &state.search_status else {
            return;
        };
        self.fill_projects(&status.projects);
        self.draw_index(status);
        // Projects may be new once the index is filled.
        if self.indexing.replace(status.indexing) && !status.indexing {
            self.ask_status();
        }
        let list = shown && self.root.visible_child_name().as_deref() == Some("list");
        let again = self.model.borrow_mut().index(status, list);
        if again {
            self.search_now();
        }
    }

    fn ask_status(&self) {
        self.ctx
            .call::<SearchStatus>(method::SEARCH_STATUS, json!({}), |_| {});
    }

    fn fill_projects(&self, projects: &[String]) {
        if *self.projects.borrow() == projects {
            return;
        }
        let chosen = self.model.borrow().project.clone();
        *self.projects.borrow_mut() = projects.to_vec();
        let mut names = vec!["All projects"];
        names.extend(projects.iter().map(String::as_str));
        self.filling.set(true);
        self.project.set_model(Some(&gtk::StringList::new(&names)));
        let at = chosen.and_then(|c| projects.iter().position(|p| *p == c));
        self.project.set_selected(at.map_or(0, |i| i as u32 + 1));
        self.filling.set(false);
    }

    fn fill_computers(self: &Rc<Self>, state: &AppState) {
        let mut hosts: Vec<String> = state.hosts.iter().map(|h| h.name.clone()).collect();
        hosts.retain(|h| h != "local");
        self.computer.set_visible(!hosts.is_empty());
        if !hosts.is_empty() {
            hosts.insert(0, "local".into());
        }
        if *self.computers.borrow() == hosts {
            return;
        }
        let mut names = vec!["Any computer"];
        names.extend(hosts.iter().map(|h| match h.as_str() {
            "local" => "This computer",
            other => other,
        }));
        // A new list starts at "Any computer": the chosen one is chosen again.
        let chosen = self.model.borrow().host.clone();
        let at = chosen
            .as_ref()
            .and_then(|c| hosts.iter().position(|h| h == c));
        self.filling.set(true);
        self.computer.set_model(Some(&gtk::StringList::new(&names)));
        self.computer.set_selected(at.map_or(0, |i| i as u32 + 1));
        self.filling.set(false);
        *self.computers.borrow_mut() = hosts;
        // It was removed: what is shown is no longer all there is.
        if chosen.is_some() && at.is_none() {
            self.model.borrow_mut().host = None;
            self.search_now();
        }
    }

    fn draw_index(&self, status: &SearchStatus) {
        self.index_bar.set_visible(status.indexing);
        if status.indexing {
            self.index_bar
                .set_fraction(status.bytes_done as f64 / status.bytes_total.max(1) as f64);
            self.index_line.set_text(&format!(
                "Reading old conversations: {} of {} files",
                status.files_done, status.files_total
            ));
        } else {
            self.index_line.set_text(&format!(
                "{} conversations indexed, {}",
                status.conversations,
                glib::format_size(status.index_bytes)
            ));
        }
    }

    fn rebuild(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.ctx
            .call::<SearchStatus>(method::SEARCH_REBUILD, json!({}), move |answer| {
                let Some(this) = weak.upgrade() else { return };
                match answer {
                    // Searched again when it is filled.
                    Ok(_) => this.model.borrow_mut().rebuilding(),
                    Err(e) => this.ctx.report(&e),
                }
            });
    }

    /// Words or a filter changed: asks after a short pause.
    fn search(self: &Rc<Self>) {
        self.refused.borrow_mut().take();
        let ticket = self.model.borrow_mut().changed();
        self.draw_results();
        let Some(ticket) = ticket else { return };
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(self.pause.get(), move || {
            if let Some(this) = weak.upgrade() {
                this.query(ticket, 0);
            }
        });
    }

    /// The same words again, at once: the index has more now.
    fn search_now(self: &Rc<Self>) {
        let ticket = self.model.borrow_mut().changed();
        if let Some(ticket) = ticket {
            self.query(ticket, 0);
        }
    }

    fn query(self: &Rc<Self>, ticket: u64, offset: u32) {
        let query = {
            let mut model = self.model.borrow_mut();
            if !model.start(ticket) {
                return;
            }
            SearchQuery {
                offset,
                ..model.query(Utc::now())
            }
        };
        self.draw_results();
        let weak = Rc::downgrade(self);
        self.ctx
            .call::<SearchResults>(method::SEARCH_QUERY, json!(query), move |answer| {
                let Some(this) = weak.upgrade() else { return };
                let answer = answer.map_err(|e| why(&e));
                this.model.borrow_mut().answered(ticket, offset, answer);
                this.draw_results();
            });
    }

    fn draw_results(self: &Rc<Self>) {
        let model = self.model.borrow();
        self.spinner.set_spinning(model.searching());
        let blank = model.words.trim().is_empty();
        let sig = crate::ctx::signature(&(
            model.results().map(|r| (&r.hits, r.more, &r.not_searched)),
            &model.problem,
            &*self.refused.borrow(),
            model.searching(),
            self.continuing.get(),
            blank,
        ));
        if sig == self.results_sig.get() {
            return;
        }
        self.results_sig.set(sig);
        clear_box(&self.results);
        for problem in [&model.problem, &*self.refused.borrow()]
            .into_iter()
            .flatten()
        {
            self.results.append(&text(problem, &["warning"]));
        }
        let Some(found) = model.results() else {
            if blank {
                self.results.append(&text(
                    "Finds what was said in Claude Code and Codex conversations on this computer, \
                     also in those started outside Switchyard.",
                    &["dim-label"],
                ));
            }
            return;
        };
        if !found.not_searched.is_empty() {
            self.results.append(&text(
                &format!(
                    "Only this computer is searched. Not searched: {}.",
                    found.not_searched.join(", ")
                ),
                &["dim-label", "caption"],
            ));
        }
        if found.hits.is_empty() && !model.searching() {
            self.results
                .append(&text("Nothing has all of these words.", &["dim-label"]));
        }
        for hit in &found.hits {
            self.results.append(&self.card(hit));
        }
        if found.more {
            let more = button("sy-search-more", "More results");
            more.set_halign(gtk::Align::Start);
            more.set_sensitive(!model.searching());
            let weak = Rc::downgrade(self);
            more.connect_clicked(move |_| {
                let Some(this) = weak.upgrade() else { return };
                let next = this.model.borrow_mut().more();
                if let Some((ticket, offset)) = next {
                    this.query(ticket, offset);
                }
            });
            self.results.append(&more);
        }
    }

    fn card(self: &Rc<Self>, hit: &SearchHit) -> gtk::Box {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.add_css_class("sy-hit");
        card.append(&text(&cut(&hit.title, 300), &["heading"]));
        card.append(&text(
            &format!(
                "{} · {} · {}",
                hit.at.with_timezone(&Local).format("%-d %b %Y"),
                hit.project,
                agent_kind_label(hit.agent)
            ),
            &["dim-label", "caption"],
        ));
        for line in &hit.lines {
            let label = marked(&search::one_line(line, 400), &[]);
            label.set_lines(2);
            label.set_ellipsize(pango::EllipsizeMode::End);
            card.append(&label);
        }
        let actions = wrap_box(8, 6);
        let read = button(&format!("sy-search-read-{}", hit.key), "Read conversation");
        let (weak, key, message) = (Rc::downgrade(self), hit.key.clone(), hit.message);
        read.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.read(&key, message);
            }
        });
        actions.append(&read);
        self.continue_buttons(
            &actions,
            &hit.key,
            hit.session_id.as_deref(),
            hit.gone,
            hit.folder_exists,
            &hit.folder,
        );
        card.append(&actions);
        card
    }

    /// Open the agent that has it, continue it, or why neither.
    fn continue_buttons(
        self: &Rc<Self>,
        into: &gtk::Box,
        key: &str,
        session: Option<&str>,
        gone: bool,
        folder_exists: bool,
        folder: &str,
    ) {
        if let Some(session) = session {
            let open = button(&format!("sy-search-open-{key}"), "Open agent");
            let (ctx, session) = (self.ctx.clone(), session.to_string());
            open.connect_clicked(move |_| ctx.command(UiCommand::OpenAgent(session.clone(), None)));
            into.append(&open);
        } else if gone {
            let words = dim_label("The original is gone");
            words.add_css_class("caption");
            words.set_margin_top(8);
            into.append(&words);
        } else {
            let (name, words) = if folder_exists {
                ("continue", "Continue from here")
            } else {
                let gone = dim_label("Its folder is gone");
                gone.add_css_class("caption");
                gone.set_margin_top(8);
                gone.set_tooltip_text(Some(folder));
                into.append(&gone);
                ("other", "Continue in another folder...")
            };
            let go = button(&format!("sy-search-{name}-{key}"), words);
            go.set_sensitive(!self.continuing.get());
            let (weak, key, folder) = (Rc::downgrade(self), key.to_string(), folder.to_string());
            go.connect_clicked(move |_| {
                let Some(this) = weak.upgrade() else { return };
                if folder_exists {
                    this.continue_in(&key, None);
                } else {
                    this.choose_folder(&key, &folder);
                }
            });
            into.append(&go);
        }
    }

    fn choose_folder(self: &Rc<Self>, key: &str, gone: &str) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title(&format!(
            "{gone} is gone. Choose the folder to continue in."
        ));
        dialog.set_accept_label(Some("Continue here"));
        let window = self.root.root().and_downcast::<gtk::Window>();
        let (weak, key) = (Rc::downgrade(self), key.to_string());
        dialog.select_folder(window.as_ref(), gio::Cancellable::NONE, move |chosen| {
            let path = chosen.ok().and_then(|f| f.path());
            if let (Some(this), Some(path)) = (weak.upgrade(), path) {
                this.continue_in(&key, Some(path.to_string_lossy().into_owned()));
            }
        });
    }

    /// "Continue from here". `folder`: another one, when the old one is gone.
    pub fn continue_in(self: &Rc<Self>, key: &str, folder: Option<String>) {
        if self.continuing.replace(true) {
            return;
        }
        self.refused.borrow_mut().take();
        self.draw();
        let weak = Rc::downgrade(self);
        let key = key.to_string();
        let asked_at = self.spot();
        self.ctx.call::<Session>(
            method::SEARCH_CONTINUE,
            json!({"key": key, "folder": folder}),
            move |answer| {
                let Some(this) = weak.upgrade() else { return };
                this.continuing.set(false);
                match answer {
                    Ok(session) => {
                        this.model.borrow_mut().continued(&key, &session.id);
                        // The owner may be elsewhere by now: they are told, not taken there.
                        if this.root.is_mapped() && this.spot() == asked_at {
                            this.ctx.command(UiCommand::OpenAgent(session.id, None));
                        } else {
                            this.ctx
                                .toast(&format!("{} was continued.", cut(&session.name, 100)));
                        }
                    }
                    Err(e) => {
                        *this.refused.borrow_mut() = Some(why(&e));
                        this.reload(&key);
                    }
                }
                this.draw();
            },
        );
    }

    /// The list, or the conversation that is read.
    fn spot(&self) -> (Option<glib::GString>, Option<String>) {
        let reading = self.model.borrow().conversation().map(|v| v.key.clone());
        (self.root.visible_child_name(), reading)
    }

    /// An agent may have the conversation by now: what is shown is read again.
    fn reload(self: &Rc<Self>, key: &str) {
        let open = self
            .model
            .borrow()
            .conversation()
            .filter(|v| v.key == key)
            .map(|v| {
                (
                    self.model.borrow().current(),
                    v.messages.first().map(|m| m.n),
                )
            });
        match open {
            Some((current, first)) => self.read(key, current.or(first).unwrap_or(0)),
            None => self.search_now(),
        }
    }

    fn draw(self: &Rc<Self>) {
        self.draw_results();
        self.draw_head();
    }

    /// Reads the conversation at a message.
    fn read(self: &Rc<Self>, key: &str, around: u32) {
        let ticket = self.model.borrow_mut().open();
        self.fetch(ticket, key, around);
    }

    fn fetch(self: &Rc<Self>, ticket: u64, key: &str, around: u32) {
        let asked = self.model.borrow().page_of(key, Some(around), None);
        self.spinner.set_spinning(true);
        let weak = Rc::downgrade(self);
        self.ctx.call::<ConversationView>(
            method::SEARCH_CONVERSATION,
            json!(asked),
            move |answer| {
                let Some(this) = weak.upgrade() else { return };
                this.spinner.set_spinning(false);
                match answer {
                    Ok(view) => {
                        let to = this.model.borrow_mut().read(ticket, view, around);
                        if let Some(to) = to {
                            this.root.set_visible_child_name("read");
                            this.draw_conversation();
                            this.show(to);
                        }
                    }
                    Err(e) => {
                        this.model.borrow_mut().read_failed(ticket, why(&e));
                        this.draw_conversation();
                        this.draw_results();
                    }
                }
            },
        );
    }

    pub fn back(self: &Rc<Self>) {
        self.model.borrow_mut().close();
        self.refused.borrow_mut().take();
        self.root.set_visible_child_name("list");
        self.store.remove_all();
        self.draw_results();
    }

    /// The next or previous match; its page is read when it is not there yet.
    fn step(self: &Rc<Self>, by: isize) {
        let step = self.model.borrow_mut().step(by);
        match step {
            None => {}
            Some(Step::Here(n)) => {
                self.draw_conversation();
                self.show(n);
            }
            Some(Step::Read { ticket, around }) => {
                self.draw_head();
                let key = self.model.borrow().conversation().map(|v| v.key.clone());
                if let Some(key) = key {
                    self.fetch(ticket, &key, around);
                }
            }
        }
    }

    fn draw_conversation(self: &Rc<Self>) {
        self.draw_head();
        let rows: Vec<Read> = {
            let model = self.model.borrow();
            let current = model.current();
            model
                .conversation()
                .map(|view| {
                    search::rows(view)
                        .into_iter()
                        .map(|row| {
                            let is = matches!(&row, Row::Part { n, .. } if Some(*n) == current);
                            (row, is)
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        splice_rows(&self.store, rows);
    }

    /// Brings message `n` into view, at the part with the searched word.
    fn show(&self, n: u32) {
        let rows: Vec<Row> = self
            .model
            .borrow()
            .conversation()
            .map(search::rows)
            .unwrap_or_default();
        let Some(at) = search::row_of(&rows, n) else {
            return;
        };
        let list = self.list.clone();
        // Once the rows are there; then once more, where the row has its place in the list.
        glib::idle_add_local_once(move || {
            if list.model().map_or(0, |m| m.n_items()) <= at as u32 {
                return;
            }
            list.scroll_to(at as u32, gtk::ListScrollFlags::NONE, None);
            glib::timeout_add_local_once(Duration::from_millis(60), move || {
                bring_up(&list, &format!("sy-search-message-{n}"));
            });
        });
    }

    fn draw_head(self: &Rc<Self>) {
        let model = self.model.borrow();
        let Some(view) = model.conversation() else {
            self.head_sig.set(0);
            return;
        };
        let match_number = model.match_number();
        let sig = crate::ctx::signature(&(
            (&view.key, &view.title, &view.session_id),
            match_number,
            &model.problem,
            &*self.refused.borrow(),
            self.continuing.get(),
        ));
        if sig == self.head_sig.get() {
            return;
        }
        self.head_sig.set(sig);
        clear_box(&self.head);
        let top = wrap_box(8, 6);
        let back = button("sy-search-back", "Results");
        let weak = Rc::downgrade(self);
        back.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.back();
            }
        });
        top.append(&back);
        if let Some((at, total)) = match_number {
            let words = dim_label(&format!("Match {at} of {total}"));
            words.set_widget_name("sy-search-match");
            words.add_css_class("numeric");
            words.set_margin_top(8);
            top.append(&words);
            for (name, icon, tooltip, by, enabled) in [
                (
                    "sy-search-prev",
                    "go-up-symbolic",
                    "Previous match",
                    -1,
                    at > 1,
                ),
                (
                    "sy-search-next",
                    "go-down-symbolic",
                    "Next match",
                    1,
                    at < total,
                ),
            ] {
                let step = icon_button(icon, tooltip);
                step.set_widget_name(name);
                step.set_sensitive(enabled);
                let weak = Rc::downgrade(self);
                step.connect_clicked(move |_| {
                    if let Some(this) = weak.upgrade() {
                        this.step(by);
                    }
                });
                top.append(&step);
            }
        }
        self.continue_buttons(
            &top,
            &view.key,
            view.session_id.as_deref(),
            view.gone,
            view.folder_exists,
            &view.folder,
        );
        self.head.append(&top);
        self.head
            .append(&text(&cut(&view.title, 300), &["title-4"]));
        let folder = dim_label(&format!(
            "{} · {}",
            agent_kind_label(view.agent),
            view.folder
        ));
        folder.add_css_class("sy-mono");
        folder.add_css_class("caption");
        folder.set_ellipsize(pango::EllipsizeMode::Middle);
        folder.set_selectable(true);
        self.head.append(&folder);
        for problem in [&model.problem, &*self.refused.borrow()]
            .into_iter()
            .flatten()
        {
            self.head.append(&text(problem, &["warning"]));
        }
    }

    fn draw_message(self: &Rc<Self>, holder: &gtk::Box, (row, current): &Read) {
        let (earlier, n, kind, at, spans, first, last, cut) = match row {
            Row::Earlier => (true, 0, MessageKind::Owner, None, None, true, true, false),
            Row::Later => (false, 0, MessageKind::Owner, None, None, true, true, false),
            Row::Part {
                n,
                kind,
                at,
                spans,
                first,
                last,
                cut,
            } => (false, *n, *kind, *at, Some(spans), *first, *last, *cut),
        };
        let Some(spans) = spans else {
            let (name, words) = if earlier {
                ("sy-search-earlier", "Earlier")
            } else {
                ("sy-search-later", "Later")
            };
            let more = button(name, words);
            more.set_halign(gtk::Align::Start);
            more.add_css_class("sy-message");
            let weak = Rc::downgrade(self);
            more.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.more_of_it(earlier);
                }
            });
            holder.append(&more);
            return;
        };
        let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
        card.set_widget_name(&format!("sy-search-message-{n}"));
        card.add_css_class("sy-message");
        for (on, class) in [
            (kind == MessageKind::Owner, "sy-owner"),
            (*current, "sy-current"),
            (first, "sy-first"),
            (last, "sy-last"),
        ] {
            if on {
                card.add_css_class(class);
            }
        }
        if first {
            let agent = self.model.borrow().conversation().map(|v| v.agent);
            let who = match kind {
                MessageKind::Owner => "You",
                MessageKind::Agent => agent.map_or("Agent", agent_kind_label),
                MessageKind::Command => "Command",
                MessageKind::Output => "Output",
            };
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let who = label(who);
            who.add_css_class("caption-heading");
            line.append(&who);
            if let Some(at) = at {
                let at = dim_label(
                    &at.with_timezone(&Local)
                        .format("%-d %b %Y, %H:%M")
                        .to_string(),
                );
                at.add_css_class("caption");
                line.append(&at);
            }
            card.append(&line);
        }
        let body = marked(spans, &[]);
        body.set_selectable(true);
        if matches!(kind, MessageKind::Command | MessageKind::Output) {
            body.add_css_class("sy-mono");
            direct(&body, false);
        }
        card.append(&body);
        if last && cut {
            card.append(&text(
                "The rest of this message is not kept in the index.",
                &["dim-label", "caption"],
            ));
        }
        holder.append(&card);
    }

    fn more_of_it(self: &Rc<Self>, earlier: bool) {
        let Some((page, asked)) = self.model.borrow().more_of_it(earlier) else {
            return;
        };
        let weak = Rc::downgrade(self);
        self.ctx.call::<ConversationView>(
            method::SEARCH_CONVERSATION,
            json!(asked),
            move |answer| {
                let Some(this) = weak.upgrade() else { return };
                match answer {
                    Ok(view) => {
                        this.model.borrow_mut().add(page, view, earlier);
                        this.draw_conversation();
                    }
                    Err(e) => this.ctx.report(&e),
                }
            },
        );
    }
}
