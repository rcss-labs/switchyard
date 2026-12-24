//! The "Environment" panel: the account the agent works in, and what it sees of tools, `PATH` and
//! variables. A variable's value is never sent to the app, so there is none to show or to copy.

use crate::ctx::{on_main, Ctx};
use crate::insight_ui::{button, buttons, column, text, while_shown, Rows};
use crate::util::{clamped, scrolled, swatch};
use adw::prelude::*;
use app_core::account;
use app_core::grouping::color_name;
use app_core::state::AppState;
use app_core::toolbox::{self, Tool};
use app_core::viewmodel::relative_time;
use chrono::Utc;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::*;

const STARTS_WITH: &str =
    "This is what the agent starts with. A command may choose another profile or context.";

#[derive(Debug)]
enum Item {
    Heading(&'static str),
    Words(String, &'static str),
    Account(&'static str, String, Option<ProjectColor>),
    Tool(Tool),
    /// True while AWS is being asked.
    LookAgain(bool),
    UseMyPath(Option<String>),
}

pub struct EnvironmentTab {
    pub root: gtk::Box,
    ctx: Rc<Ctx>,
    rows: Rows,
    agent: RefCell<Option<String>>,
    shown: Cell<bool>,
}

impl EnvironmentTab {
    pub fn new(ctx: Rc<Ctx>) -> Rc<EnvironmentTab> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_widget_name("sy-environment");
        let rows = Rows::new(6);
        root.append(&scrolled(&clamped(&rows.root, 760)));
        let tab = Rc::new(EnvironmentTab {
            root,
            ctx: ctx.clone(),
            rows,
            agent: RefCell::default(),
            shown: Cell::new(false),
        });
        let weak = Rc::downgrade(&tab);
        while_shown(
            &tab.root,
            &ctx,
            move |controller, shown| {
                if let Some(tab) = weak.upgrade() {
                    tab.shown.set(shown);
                    let id = tab.agent.borrow().clone().filter(|_| shown);
                    controller.show_account(id.clone());
                    controller.show_toolbox(id);
                }
            },
            // What is read on this computer alone; AWS is not asked.
            Some((60, |controller| controller.load_account(true, false))),
        );
        tab
    }

    pub fn set_agent(&self, id: &str) {
        self.agent.replace(Some(id.to_string()));
    }

    pub fn refresh(&self, state: &AppState) {
        if !self.shown.get() {
            return;
        }
        let Some(id) = self.agent.borrow().clone() else {
            return;
        };
        let mut items: Vec<Item> = vec![];
        self.account_items(state, &id, &mut items);
        if state.has(CAPABILITY_TOOLBOX) {
            tool_items(state, &id, &mut items);
        }
        items.push(Item::LookAgain(
            state.insight.asking_aws() == Some(id.as_str()),
        ));
        let items: Vec<(String, Item)> = items
            .into_iter()
            .enumerate()
            .map(|(at, item)| (at.to_string(), item))
            .collect();
        self.rows.set(&items, |item| self.build(item));
    }

    fn account_items(&self, state: &AppState, id: &str, items: &mut Vec<Item>) {
        if !state.has(CAPABILITY_ACCOUNT) {
            return;
        }
        let part = &state.insight.account;
        items.push(Item::Heading("Account"));
        if let Some(error) = &part.error {
            items.push(Item::Words(error.clone(), "error"));
        }
        let read = part
            .value
            .as_ref()
            .filter(|_| part.of().is_some_and(|k| k == id));
        let kept = state.agents.get(id).and_then(|s| s.account.as_ref());
        let Some(found) = read.or(kept) else {
            items.push(Item::Words("Not known yet.".into(), "dim-label"));
            return;
        };
        for (heading, words, colour) in account::lines(found, state.settings.as_ref()) {
            items.push(Item::Account(heading, words, colour));
        }
        for note in &found.notes {
            items.push(Item::Words(
                app_core::copies::visible(note),
                "caption dim-label",
            ));
        }
        // Said once: Core may say it among its notes.
        if !found.notes.iter().any(|note| note == STARTS_WITH) {
            items.push(Item::Words(STARTS_WITH.into(), "caption dim-label"));
        }
    }

    fn build(&self, item: &Item) -> gtk::Widget {
        match item {
            Item::Heading(words) => {
                let heading = text(words, "heading");
                heading.set_margin_top(10);
                heading.upcast()
            }
            Item::Words(words, css) => text(words, css).upcast(),
            Item::Account(heading, words, colour) => {
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                if let Some(colour) = colour {
                    let mark = swatch(&format!("sy-project-{}", color_name(*colour)));
                    mark.set_valign(gtk::Align::Center);
                    line.append(&mark);
                }
                line.append(&text(&format!("{heading}: {words}"), ""));
                line.upcast()
            }
            Item::Tool(tool) => {
                let card = column(2, []);
                card.set_widget_name(&format!("sy-tool-{}", tool.name));
                card.add_css_class("card");
                card.add_css_class("sy-insight-card");
                card.append(&text(&tool.name, "heading"));
                if let Some(mark) = &tool.mark {
                    card.append(&text(mark, "warning"));
                }
                card.append(&text(&format!("Agent: {}", tool.agent), "caption"));
                card.append(&text(
                    &format!("Your terminal: {}", tool.terminal),
                    "caption dim-label",
                ));
                card.upcast()
            }
            Item::LookAgain(asking) => {
                let controller = self.ctx.controller.clone();
                let words = if *asking {
                    "Asking AWS\u{2026}"
                } else {
                    "Look again"
                };
                let again = button(words, "sy-look-again", move |_| {
                    controller.load_toolbox(true);
                    controller.load_account(true, true);
                });
                again.set_sensitive(!asking);
                buttons([again]).upcast()
            }
            Item::UseMyPath(host) => {
                let (ctx, host) = (self.ctx.clone(), host.clone());
                let line = column(4, []);
                let on = host.clone().unwrap_or_default();
                let used = button(
                    "Use my terminal's PATH from now",
                    "sy-use-path",
                    move |_| {
                        let (controller, host) = (ctx.controller.clone(), host.clone());
                        let ctx = ctx.clone();
                        on_main(
                            move |done| controller.refresh_path(host.as_deref(), done),
                            move |result: app_core::RpcResult<()>| match result {
                                Ok(()) => ctx.toast("The PATH of your terminal is used from now."),
                                Err(e) => ctx.toast(&app_core::copies::visible(&e.user_message())),
                            },
                        );
                    },
                );
                used.set_tooltip_text(Some(&on));
                line.append(&buttons([used]));
                line.append(&text(
                    "A running agent keeps the PATH it has.",
                    "caption dim-label",
                ));
                line.upcast()
            }
        }
    }
}

fn tool_items(state: &AppState, id: &str, items: &mut Vec<Item>) {
    let part = &state.insight.toolbox;
    items.push(Item::Heading("Tools"));
    if let Some(error) = &part.error {
        items.push(Item::Words(error.clone(), "error"));
    }
    let Some(found) = part
        .value
        .as_ref()
        .filter(|_| part.of().is_some_and(|k| k == id))
    else {
        items.push(Item::Words("Reading\u{2026}".into(), "dim-label"));
        return;
    };
    if let Some(status) = toolbox::status(found) {
        items.push(Item::Words(status.into(), "dim-label"));
    }
    if let Some(at) = found.read_at {
        items.push(Item::Words(
            format!("Read {}.", relative_time(at, Utc::now())),
            "caption dim-label",
        ));
    }
    items.extend(toolbox::tools(found).into_iter().map(Item::Tool));
    for note in &found.notes {
        items.push(Item::Words(
            app_core::copies::visible(note),
            "caption dim-label",
        ));
    }
    let path = toolbox::path(found);
    if !path.is_empty() {
        items.push(Item::Heading("PATH"));
        items.extend(
            path.into_iter()
                .map(|p| Item::Words(p, "monospace caption")),
        );
        if toolbox::path_differs(found) {
            let host = state.agents.get(id).map(|s| s.host.clone());
            let host = host.filter(|h| app_core::otherhosts::elsewhere(h));
            items.push(Item::UseMyPath(host));
        }
    }
    let variables = toolbox::variables(found);
    if !variables.is_empty() {
        items.push(Item::Heading("Variables"));
        items.push(Item::Words("Names only.".into(), "caption dim-label"));
        items.extend(variables.into_iter().map(|(name, facts)| {
            let words = match facts.is_empty() {
                true => name,
                false => format!("{name} \u{b7} {facts}"),
            };
            Item::Words(words, "caption")
        }));
    }
}
