//! The page "Telemetry" of Settings. The words are in `app_core::telemetry`. What Core or the
//! collector says is plain text, never markup.

use crate::connectors::plain;
use crate::ctx::Ctx;
use crate::util::*;
use adw::prelude::*;
use app_core::state::AppState;
use app_core::telemetry::*;
use app_core::{RpcError, RpcResult};
use chrono::Utc;
use gtk::glib;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use switchyard_proto::*;

/// How often the status is asked while the page is shown.
const ASK_EVERY: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 10_000 });

/// The overrule of one tool: its row, and what its choices were made from.
struct Own {
    row: adw::ComboRow,
    shown: RefCell<Shown>,
}

#[derive(Default)]
struct Shown {
    /// The word that is shown, and the word that is saved.
    word: String,
    stored: String,
    /// The labels of the choices now in the row.
    labels: Vec<String>,
}

impl Own {
    fn new(tool: &str) -> Own {
        let row = adw::ComboRow::new();
        row.set_use_markup(false);
        row.set_title(&tool_name(tool));
        row.set_widget_name(&format!("sy-telemetry-own-{tool}"));
        Own {
            row,
            shown: RefCell::default(),
        }
    }

    /// Shows `word`; `stored` is the word that is saved, which stays listed while it is unknown.
    fn show(&self, word: &str, stored: &str) {
        let (labels, at) = own_choices(word, stored);
        let list = string_list(&labels.iter().map(String::as_str).collect::<Vec<_>>());
        // Not borrowed while the row changes: its signals ask for `word`.
        let before = self.shown.replace(Shown {
            word: word.into(),
            stored: stored.into(),
            labels: labels.clone(),
        });
        if before.labels != labels {
            self.row.set_model(Some(&list));
        }
        self.row.set_selected(at);
    }

    fn word(&self) -> String {
        let shown = self.shown.borrow();
        own_word(self.row.selected(), &shown.word, &shown.stored)
    }
}

pub struct TelemetryPage {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    /// What the widgets were filled from.
    base: RefCell<Settings>,
    on: adw::SwitchRow,
    address: adw::EntryRow,
    address_error: gtk::Label,
    /// Agents, repositories, computers, custom tools and subagent types.
    names: [adw::SwitchRow; 4],
    claude: Own,
    codex: Own,
    tools: adw::PreferencesGroup,
    /// Rows of tools of a kind this page does not know.
    others: RefCell<Vec<adw::ActionRow>>,
    saved: gtk::Label,
    unsaved: gtk::Label,
    /// Why the status could not be asked; what was last known stays beside it.
    unasked: gtk::Label,
    tested: gtk::Label,
    status: gtk::Label,
    problem: gtk::Label,
    timer: Cell<Option<glib::SourceId>>,
    /// Counts the tests and the saves that worked: an answer to a test that is not the newest
    /// is dropped.
    tests: Cell<u32>,
    /// Counts the status asks; an answer older than the one shown is dropped.
    asks: Cell<u32>,
    shown_ask: Cell<u32>,
}

/// The settings of Core as they came, and as the typed settings read them.
fn read_settings(fresh: Value) -> RpcResult<(Value, Settings)> {
    let parsed =
        serde_json::from_value(fresh.clone()).map_err(|e| RpcError::Decode(e.to_string()))?;
    Ok((fresh, parsed))
}

/// A line under a group of rows, hidden while it says nothing.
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

fn note(text: &str) -> gtk::Label {
    let label = plain(text);
    label.add_css_class("dim-label");
    label.add_css_class("caption");
    label.set_margin_top(6);
    label
}

impl TelemetryPage {
    pub fn new(ctx: Rc<Ctx>, state: &AppState) -> Rc<TelemetryPage> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 18);
        root.set_widget_name("sy-telemetry");
        let settings = state.settings.clone().unwrap_or_default();

        let sending = group("", INTRO);
        let on = adw::SwitchRow::new();
        on.set_title("Send telemetry");
        on.set_widget_name("sy-telemetry-on");
        let address = entry_row("Address", "");
        address.set_widget_name("sy-telemetry-address");
        let address_error = line("sy-telemetry-address-error");
        address_error.add_css_class("sy-conn-problem");
        address_error.set_margin_top(6);
        sending.add(&on);
        sending.add(&address);
        sending.add(&address_error);
        sending.add(&note(
            "A collector with Grafana on this computer: docs/telemetry.md",
        ));
        root.append(&sending);

        let shared = group(
            "Names",
            "Without them: times, states and models. Tokens and cost never carry a name.",
        );
        let names = [
            ("Names of agents", "agents"),
            ("Repositories", "repositories"),
            ("Computers", "hosts"),
            ("Custom tools and subagent types", "tools"),
        ]
        .map(|(title, name)| {
            let row = adw::SwitchRow::new();
            row.set_title(title);
            row.set_widget_name(&format!("sy-telemetry-name-{name}"));
            shared.add(&row);
            row
        });
        root.append(&shared);

        let tools = group(
            "The tools\u{2019} own telemetry",
            "What a tool sends itself is left out, unless you choose otherwise.",
        );
        let (claude, codex) = (Own::new("claude"), Own::new("codex"));
        tools.add(&claude.row);
        tools.add(&codex.row);
        let tool_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        tool_box.append(&tools);
        tool_box.append(&note("On hosts Switchyard could not look."));
        root.append(&tool_box);

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bar.set_halign(gtk::Align::End);
        let saved = plain("");
        saved.set_widget_name("sy-telemetry-saved");
        saved.add_css_class("dim-label");
        saved.set_max_width_chars(60);
        let save = gtk::Button::with_label("Save");
        save.set_widget_name("sy-settings-save");
        save.add_css_class("suggested-action");
        save.set_valign(gtk::Align::Center);
        bar.append(&saved);
        bar.append(&save);
        root.append(&bar);

        let below = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let test = gtk::Button::with_label("Test");
        test.set_widget_name("sy-telemetry-test");
        let show = gtk::Button::with_label("Show what would be sent");
        show.set_widget_name("sy-telemetry-show");
        buttons.append(&test);
        buttons.append(&show);
        let unsaved = line("sy-telemetry-unsaved");
        unsaved.add_css_class("dim-label");
        let tested = line("sy-telemetry-tested");
        let status = line("sy-telemetry-status");
        status.add_css_class("dim-label");
        let problem = line("sy-telemetry-problem");
        problem.add_css_class("sy-conn-problem");
        let unasked = line("sy-telemetry-unasked");
        unasked.add_css_class("sy-conn-problem");
        below.append(&buttons);
        below.append(&unsaved);
        below.append(&tested);
        below.append(&status);
        below.append(&problem);
        below.append(&unasked);
        root.append(&below);

        let page = Rc::new(TelemetryPage {
            root,
            ctx,
            base: RefCell::new(settings),
            on,
            address,
            address_error,
            names,
            claude,
            codex,
            tools,
            others: RefCell::default(),
            saved,
            unsaved,
            unasked,
            tested,
            status,
            problem,
            timer: Cell::default(),
            tests: Cell::default(),
            asks: Cell::default(),
            shown_ask: Cell::default(),
        });
        let base = page.base.borrow().telemetry.clone();
        page.fill(&base, &base);

        // Every widget of the draft says when it no longer is what is saved.
        let note = |page: &Rc<TelemetryPage>| {
            let weak = Rc::downgrade(page);
            move || {
                if let Some(page) = weak.upgrade() {
                    page.note_unsaved();
                }
            }
        };
        for row in std::iter::once(&page.on).chain(&page.names) {
            let note = note(&page);
            row.connect_active_notify(move |_| note());
        }
        for own in [&page.claude, &page.codex] {
            let note = note(&page);
            own.row.connect_selected_notify(move |_| note());
        }
        let changed_address = note(&page);
        page.address.connect_changed(move |_| changed_address());
        // What Core said of the address is about what was typed then.
        let error = page.address_error.clone();
        page.address.connect_changed(move |_| say(&error, ""));
        let weak = Rc::downgrade(&page);
        save.connect_clicked(move |button| {
            if let Some(page) = weak.upgrade() {
                page.save(button);
            }
        });
        let weak = Rc::downgrade(&page);
        test.connect_clicked(move |button| {
            if let Some(page) = weak.upgrade() {
                page.test(button);
            }
        });
        let weak = Rc::downgrade(&page);
        show.connect_clicked(move |button| {
            if let Some(page) = weak.upgrade() {
                page.preview(button);
            }
        });
        // The status is asked only while the page is on screen.
        let weak = Rc::downgrade(&page);
        page.root.connect_map(move |_| {
            if let Some(page) = weak.upgrade() {
                // They may have been changed elsewhere while the page was away.
                page.ctx.controller.load_settings();
                page.watch();
            }
        });
        let weak = Rc::downgrade(&page);
        page.root.connect_unmap(move |_| {
            if let Some(timer) = weak.upgrade().and_then(|page| page.timer.take()) {
                timer.remove();
            }
        });
        page
    }

    /// Puts these settings in the widgets.
    fn fill(&self, shown: &TelemetrySettings, stored: &TelemetrySettings) {
        self.on.set_active(shown.on);
        if self.address.text() != shown.endpoint {
            self.address.set_text(&shown.endpoint);
        }
        let names = [
            shown.names.agents,
            shown.names.repositories,
            shown.names.hosts,
            shown.names.custom_tools,
        ];
        for (row, on) in self.names.iter().zip(names) {
            row.set_active(on);
        }
        self.claude.show(&shown.own.claude, &stored.own.claude);
        self.codex.show(&shown.own.codex, &stored.own.codex);
    }

    /// What the widgets hold.
    fn draft(&self) -> TelemetrySettings {
        let [agents, repositories, hosts, custom_tools] = &self.names;
        TelemetrySettings {
            on: self.on.is_active(),
            endpoint: self.address.text().to_string(),
            names: TelemetryNames {
                agents: agents.is_active(),
                repositories: repositories.is_active(),
                hosts: hosts.is_active(),
                custom_tools: custom_tools.is_active(),
            },
            own: TelemetryOwn {
                claude: self.claude.word(),
                codex: self.codex.word(),
            },
        }
    }

    fn is_unsaved(&self) -> bool {
        changed(&self.draft(), &self.base.borrow().telemetry)
    }

    fn note_unsaved(&self) {
        // Not while the widgets are being filled from what is being taken over.
        if self.base.try_borrow_mut().is_ok() {
            say(&self.unsaved, if self.is_unsaved() { UNSAVED } else { "" });
        }
    }

    /// Takes over what changed elsewhere; what the owner changed here stays.
    pub fn refresh(&self, state: &AppState) {
        let Some(now) = &state.settings else {
            return;
        };
        let stored = self.base.borrow().telemetry.clone();
        if changed(&now.telemetry, &stored) {
            let draft = merged(&self.draft(), &stored, &now.telemetry);
            self.base.replace(now.clone());
            self.fill(&draft, &now.telemetry);
            self.note_unsaved();
        }
    }

    fn watch(self: &Rc<Self>) {
        self.ask();
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local(ASK_EVERY, move || match weak.upgrade() {
            Some(page) => {
                page.ask();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        if let Some(old) = self.timer.replace(Some(timer)) {
            old.remove();
        }
    }

    fn ask(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let number = self.asks.get() + 1;
        self.asks.set(number);
        self.ctx.call::<Value>(
            method::TELEMETRY_STATUS,
            json!({}),
            move |answer: RpcResult<Value>| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if number < page.shown_ask.get() {
                    return;
                }
                page.shown_ask.set(number);
                match answer.and_then(read_status) {
                    Ok((status, tools)) => {
                        say(&page.unasked, "");
                        page.show_status(&status, &tools);
                    }
                    Err(e) => say(
                        &page.unasked,
                        &format!("Could not ask for the status: {}", e.user_message()),
                    ),
                }
            },
        );
    }

    fn show_status(&self, status: &TelemetryStatus, tools: &[Tool]) {
        say(&self.status, &status_line(status, Utc::now()));
        let problem = status.problem.as_ref();
        say(
            &self.problem,
            &problem.map_or(String::new(), |p| format!("\u{25b2} {p}")),
        );
        for row in self.others.take() {
            self.tools.remove(&row);
        }
        for tool in tools {
            let (found, left) = tool_lines(tool);
            let words = if left.is_empty() {
                found
            } else {
                format!("{found}\n{left}")
            };
            match tool.agent.as_str() {
                "claude" => self.claude.row.set_subtitle(&words),
                "codex" => self.codex.row.set_subtitle(&words),
                other => {
                    let row = adw::ActionRow::new();
                    row.set_use_markup(false);
                    row.set_title(&tool_name(other));
                    row.set_subtitle(&words);
                    row.set_widget_name(&format!("sy-telemetry-tool-{other}"));
                    self.tools.add(&row);
                    self.others.borrow_mut().push(row);
                }
            }
        }
    }

    /// `settings.save` replaces `telemetry` whole, so what is stored is read first: a switch that
    /// another app turned off since then must not be sent back on. What is sent is made from the
    /// draft of the click, not from the widgets when the answer comes.
    fn save(self: &Rc<Self>, button: &gtk::Button) {
        button.set_sensitive(false);
        say(&self.saved, "");
        say(&self.address_error, "");
        let clicked = self.draft();
        let (button, weak) = (button.clone(), Rc::downgrade(self));
        self.ctx.call::<Value>(
            method::SETTINGS_GET,
            json!({}),
            move |fresh: RpcResult<Value>| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                match fresh.and_then(read_settings) {
                    Ok(fresh) => page.send(fresh, clicked, false, button),
                    Err(e) => {
                        button.set_sensitive(true);
                        say(&page.saved, &e.user_message());
                    }
                }
            },
        );
    }

    /// Saves `clicked` on top of what is stored now. `second` is the try with the stored address,
    /// after Core refused the one that was typed while telemetry was being switched off.
    fn send(
        self: &Rc<Self>,
        fresh: (Value, Settings),
        clicked: TelemetrySettings,
        second: bool,
        button: gtk::Button,
    ) {
        let (raw, stored) = fresh;
        let base = self.base.borrow().telemetry.clone();
        let sent = merged(&clicked, &base, &stored.telemetry);
        if sent == stored.telemetry {
            button.set_sensitive(true);
            return self.on_saved(&clicked, stored, sent, second);
        }
        // Unknown keys of a newer Core stay as they are: the typed draft is laid over them.
        let typed = serde_json::to_value(&sent).unwrap_or(Value::Null);
        let telemetry = laid_over(raw.get("telemetry").cloned().unwrap_or(Value::Null), &typed);
        let weak = Rc::downgrade(self);
        self.ctx.call::<Value>(
            method::SETTINGS_SAVE,
            json!({"settings": {"telemetry": telemetry}}),
            move |result: RpcResult<Value>| {
                button.set_sensitive(true);
                let Some(page) = weak.upgrade() else {
                    return;
                };
                let error = match result {
                    Ok(_) => return page.on_saved(&clicked, stored, sent, second),
                    Err(e) => e,
                };
                match refusal(&error) {
                    // A bad address must not keep telemetry on. Only while this save switches it
                    // off: else what was typed stays, to be put right.
                    Some(_)
                        if stored.telemetry.on
                            && !sent.on
                            && sent.endpoint != stored.telemetry.endpoint =>
                    {
                        let mut again = clicked;
                        again.endpoint = stored.telemetry.endpoint.clone();
                        button.set_sensitive(false);
                        page.send((raw, stored), again, true, button);
                    }
                    Some(why) => say(&page.address_error, &why),
                    None => say(&page.saved, &error.user_message()),
                }
            },
        );
    }

    /// A save that worked: what is shown is what was clicked, as far as it is still the draft.
    fn on_saved(
        self: &Rc<Self>,
        clicked: &TelemetrySettings,
        mut stored: Settings,
        sent: TelemetrySettings,
        second: bool,
    ) {
        stored.telemetry = sent.clone();
        let now = merged(&self.draft(), clicked, &sent);
        self.base.replace(stored);
        self.fill(&now, &sent);
        self.note_unsaved();
        if second {
            say(
                &self.address_error,
                "Switched off. The address was not saved.",
            );
        }
        say(&self.saved, "Saved");
        // A test that is still under way is of what was saved before.
        self.tests.set(self.tests.get() + 1);
        say(&self.tested, "");
        // The app's copy is older than the page now, and must not be put back on it.
        self.ctx.controller.load_settings();
        self.ask();
    }

    fn test(self: &Rc<Self>, button: &gtk::Button) {
        button.set_sensitive(false);
        say(&self.tested, "Testing\u{2026}");
        let unsaved = self.is_unsaved();
        let number = self.tests.get() + 1;
        self.tests.set(number);
        let (button, weak) = (button.clone(), Rc::downgrade(self));
        self.ctx
            .call::<TelemetryTested>(method::TELEMETRY_TEST, json!({}), move |answer| {
                button.set_sensitive(true);
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if page.tests.get() != number {
                    return;
                }
                match answer {
                    Ok(tested) => say(&page.tested, &tested_line(&tested, unsaved)),
                    Err(e) => say(
                        &page.tested,
                        &format!("The test failed: {}", e.user_message()),
                    ),
                }
                page.ask();
            });
    }

    fn preview(self: &Rc<Self>, button: &gtk::Button) {
        button.set_sensitive(false);
        let (button, weak) = (button.clone(), Rc::downgrade(self));
        self.ctx
            .call::<TelemetryPreview>(method::TELEMETRY_PREVIEW, json!({}), move |answer| {
                button.set_sensitive(true);
                let Some(page) = weak.upgrade() else {
                    return;
                };
                match answer {
                    Ok(preview) if page.root.is_mapped() => page.present(&preview),
                    Ok(_) => {}
                    Err(e) => say(&page.tested, &e.user_message()),
                }
            });
    }

    fn present(&self, preview: &TelemetryPreview) {
        let text = gtk::TextView::builder()
            .editable(false)
            .monospace(true)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(12)
            .bottom_margin(12)
            .left_margin(12)
            .right_margin(12)
            .build();
        text.set_widget_name("sy-telemetry-preview-text");
        set_text(&text, &shown(&preview.body));
        // `set_text` leaves the cursor at the end, and the first click would jump there.
        let buffer = text.buffer();
        buffer.place_cursor(&buffer.start_iter());
        let framed = scrolled(&text);
        framed.add_css_class("card");
        framed.set_overflow(gtk::Overflow::Hidden);
        let said = note(&format!(
            "What the next request to {} would hold. Nothing was sent.",
            preview.path
        ));
        let column = gtk::Box::new(gtk::Orientation::Vertical, 12);
        for side in [
            gtk::Widget::set_margin_top,
            gtk::Widget::set_margin_bottom,
            gtk::Widget::set_margin_start,
            gtk::Widget::set_margin_end,
        ] {
            side(column.upcast_ref(), 18);
        }
        column.append(&said);
        if self.is_unsaved() {
            let unsaved = note(UNSAVED);
            unsaved.set_widget_name("sy-telemetry-preview-unsaved");
            column.append(&unsaved);
        }
        column.append(&framed);
        let copy = gtk::Button::with_label("Copy");
        copy.set_widget_name("sy-telemetry-copy");
        let (ctx, body) = (self.ctx.clone(), preview.body.clone());
        copy.connect_clicked(move |button| {
            button.clipboard().set_text(&body);
            ctx.toast("Copied");
            button.set_label("Copied");
        });
        let header = adw::HeaderBar::new();
        header.pack_start(&copy);
        let view = adw::ToolbarView::new();
        view.set_widget_name("sy-telemetry-preview");
        view.add_top_bar(&header);
        view.set_content(Some(&column));
        let dialog = adw::Dialog::new();
        dialog.set_title("What would be sent");
        dialog.set_content_width(720);
        dialog.set_content_height(560);
        dialog.set_child(Some(&view));
        dialog.present(Some(&self.root));
    }
}
