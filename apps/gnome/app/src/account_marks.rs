//! The small marks of the account at the top of an agent's page.

use crate::ctx::Ctx;
use crate::util::{clear_box, swatch, wrap_box};
use adw::prelude::*;
use app_core::account;
use app_core::grouping::color_name;
use app_core::state::AppState;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::{
    method, Account, AccountMark, MarkKind, ProjectColor, Session, CAPABILITY_ACCOUNT, LOCAL_HOST,
};

/// A line that is hidden while there is nothing to say.
pub fn line() -> gtk::Button {
    let button = gtk::Button::new();
    button.set_widget_name("sy-account-marks");
    button.add_css_class("flat");
    button.set_focus_on_click(false);
    button.set_tooltip_text(Some("The account this agent works in"));
    button.set_halign(gtk::Align::Start);
    button.set_margin_start(8);
    button.set_visible(false);
    button
}

pub fn update(button: &gtk::Button, state: &AppState, session: &Session) {
    let marks = session
        .account
        .as_ref()
        .filter(|_| state.has(CAPABILITY_ACCOUNT))
        .map(|a| account::marks(a, state.settings.as_ref()))
        .unwrap_or_default();
    button.set_visible(!marks.is_empty());
    let said = format!("{marks:?}");
    if button
        .child()
        .is_some_and(|c| c.widget_name() == said.as_str())
    {
        return;
    }
    let row = wrap_box(10, 2);
    row.set_widget_name(&said);
    clear_box(&row);
    for mark in marks {
        let one = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        if let Some(colour) = mark.colour {
            let dot = swatch(&format!("sy-project-{}", color_name(colour)));
            dot.set_valign(gtk::Align::Center);
            one.append(&dot);
        }
        let words = gtk::Label::new(Some(&mark.words));
        words.add_css_class("caption");
        words.set_ellipsize(gtk::pango::EllipsizeMode::End);
        one.append(&words);
        row.append(&one);
    }
    button.set_child(Some(&row));
}

/// "This agent will work as ..." on the sheet of a new agent. AWS is asked only on the button.
pub fn preview(
    ctx: &Rc<Ctx>,
    repo: &adw::EntryRow,
    host: &adw::ComboRow,
    hosts: Rc<RefCell<Vec<String>>>,
) -> Option<gtk::Box> {
    if !ctx.controller.snapshot().has(CAPABILITY_ACCOUNT) {
        return None;
    }
    let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
    root.set_widget_name("sy-account-preview");
    let words = crate::insight_ui::text("", "caption dim-label");
    root.append(&words);
    let asked = Rc::new(Cell::new(0u64));
    let ask: Rc<dyn Fn(bool)> = Rc::new({
        let ctx = Rc::downgrade(ctx);
        let (repo, host, words) = (repo.downgrade(), host.downgrade(), words.downgrade());
        move |ask_aws| {
            let (Some(ctx), Some(repo), Some(host)) =
                (ctx.upgrade(), repo.upgrade(), host.upgrade())
            else {
                return;
            };
            let mut params = serde_json::json!({});
            let folder = repo.text().trim().to_string();
            if !folder.is_empty() {
                params["repo"] = folder.into();
            }
            let chosen = hosts.borrow().get(host.selected() as usize).cloned();
            if let Some(chosen) = chosen.filter(|h| !h.is_empty() && h != LOCAL_HOST) {
                params["host"] = chosen.into();
            }
            if ask_aws {
                params["ask_aws"] = true.into();
            }
            let number = asked.get() + 1;
            asked.set(number);
            let (asked, words, state) = (asked.clone(), words.clone(), Rc::downgrade(&ctx));
            ctx.call::<Account>(method::ACCOUNTS_PREVIEW, params, move |result| {
                let (Some(words), Some(ctx)) = (words.upgrade(), state.upgrade()) else {
                    return;
                };
                // An older answer is about another folder.
                if asked.get() != number {
                    return;
                }
                let said = match result {
                    Ok(found) => {
                        let settings = ctx.controller.snapshot().settings;
                        let lines: Vec<String> = account::lines(&found, settings.as_ref())
                            .into_iter()
                            .map(|(heading, words, _)| format!("{heading}: {words}"))
                            .collect();
                        format!("This agent will work as\n{}", lines.join("\n"))
                    }
                    Err(e) => format!("Account not known: {}", e.user_message()),
                };
                words.set_text(&said);
            });
        }
    });
    // Not for every letter that is typed.
    let waiting: Rc<Cell<u64>> = Rc::default();
    let later = {
        let ask = ask.clone();
        move || {
            let turn = waiting.get() + 1;
            waiting.set(turn);
            let (waiting, ask) = (waiting.clone(), ask.clone());
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                if waiting.get() == turn {
                    ask(false);
                }
            });
        }
    };
    let typed = later.clone();
    repo.connect_changed(move |_| typed());
    host.connect_selected_notify(move |_| later());
    let again = ask.clone();
    root.append(&crate::insight_ui::buttons([crate::insight_ui::button(
        "Ask AWS",
        "sy-ask-aws",
        move |_| again(true),
    )]));
    ask(false);
    Some(root)
}

const KINDS: [(MarkKind, &str); 3] = [
    (MarkKind::AwsAccount, "AWS account"),
    (MarkKind::KubeContext, "Kubernetes context"),
    (MarkKind::GithubLogin, "GitHub login"),
];

struct MarkRow {
    root: gtk::Box,
    kind: gtk::DropDown,
    value: gtk::Entry,
    name: gtk::Entry,
    colour: gtk::DropDown,
}

/// The owner's names and colours for accounts, in the settings.
#[derive(Clone)]
pub struct MarksEditor {
    pub root: gtk::Box,
    list: gtk::Box,
    rows: Rc<RefCell<Vec<Rc<MarkRow>>>>,
}

impl MarksEditor {
    pub fn new(marks: &[AccountMark]) -> MarksEditor {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.set_widget_name("sy-mark-editor");
        root.append(&crate::insight_ui::text(
            "Names and colours of accounts",
            "heading",
        ));
        let list = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.append(&list);
        let editor = MarksEditor {
            root,
            list,
            rows: Rc::default(),
        };
        for mark in marks {
            editor.add(Some(mark));
        }
        let again = editor.clone();
        editor
            .root
            .append(&crate::insight_ui::buttons([crate::insight_ui::button(
                "Add a name",
                "sy-mark-add",
                move |_| again.add(None),
            )]));
        editor
    }

    fn add(&self, mark: Option<&AccountMark>) {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.set_widget_name("sy-mark");
        root.add_css_class("card");
        root.add_css_class("sy-insight-card");
        let kind = gtk::DropDown::from_strings(&KINDS.map(|k| k.1));
        let colours: Vec<&str> = ProjectColor::ALL.iter().map(|c| color_name(*c)).collect();
        let colour = gtk::DropDown::from_strings(&colours);
        let choices = wrap_box(6, 4);
        choices.append(&kind);
        choices.append(&colour);
        root.append(&choices);
        let entry = |words: &str, text: &str| {
            let entry = gtk::Entry::new();
            entry.set_placeholder_text(Some(words));
            entry.set_width_chars(1);
            entry.set_text(text);
            root.append(&entry);
            entry
        };
        let value = entry(
            "Account number, context or login",
            mark.map_or("", |m| &m.value),
        );
        let name = entry("Your name for it", mark.map_or("", |m| &m.name));
        if let Some(mark) = mark {
            let at = KINDS.iter().position(|k| k.0 == mark.kind).unwrap_or(0);
            kind.set_selected(at as u32);
            let at = ProjectColor::ALL.iter().position(|c| *c == mark.colour);
            colour.set_selected(at.unwrap_or(0) as u32);
        }
        let row = Rc::new(MarkRow {
            root: root.clone(),
            kind,
            value,
            name,
            colour,
        });
        let (rows, list, weak) = (
            Rc::downgrade(&self.rows),
            self.list.downgrade(),
            Rc::downgrade(&row),
        );
        root.append(&crate::insight_ui::buttons([crate::insight_ui::button(
            "Remove",
            "sy-mark-remove",
            move |_| {
                let (Some(rows), Some(list), Some(row)) =
                    (rows.upgrade(), list.upgrade(), weak.upgrade())
                else {
                    return;
                };
                rows.borrow_mut().retain(|r| !Rc::ptr_eq(r, &row));
                list.remove(&row.root);
            },
        )]));
        self.list.append(&root);
        self.rows.borrow_mut().push(row);
    }

    /// The rows that say both what and how it is called.
    pub fn marks(&self) -> Vec<AccountMark> {
        let rows = self.rows.borrow().clone();
        rows.iter()
            .filter_map(|row| {
                let value = row.value.text().trim().to_string();
                let name = row.name.text().trim().to_string();
                (!value.is_empty() && !name.is_empty()).then(|| AccountMark {
                    kind: KINDS[row.kind.selected() as usize % KINDS.len()].0,
                    value,
                    name,
                    colour: ProjectColor::ALL
                        [row.colour.selected() as usize % ProjectColor::ALL.len()],
                })
            })
            .collect()
    }
}
