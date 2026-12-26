//! Every field of a template. The widgets change the template only by the owner's own hand: what
//! is set from code, also a list that is filled when the repositories arrive, is not an edit.

use crate::ctx::Ctx;
use crate::kind_notes::with_kind;
use crate::util::*;
use adw::prelude::*;
use app_core::agent_kinds::{self, Kind};
use app_core::api_types::Template;
use app_core::grouping::COLORS;
use app_core::state::AppState;
use app_core::templates::{blank_names, parts, Part};
use app_core::viewmodel::agent_kind_label;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use switchyard_proto::*;

const WORKSPACES: [WorkspaceKind; 3] = [
    WorkspaceKind::Worktree,
    WorkspaceKind::Folder,
    WorkspaceKind::Scratch,
];
const REMOTE: [Option<bool>; 3] = [None, Some(true), Some(false)];
const NO_REPO: &str = "Chosen when it starts";

/// Made-up values, to see how a message with blanks reads.
fn samples() -> BTreeMap<String, String> {
    [
        ("ticket", "DO-4755"),
        ("title", "Add alarm for NAT gateway port exhaustion"),
        ("link", "https://acme.atlassian.net/browse/DO-4755"),
        (
            "description",
            "Builds failed for 40 minutes before anybody noticed.",
        ),
        ("pull request", "https://github.com/acme/infra/pull/231"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

/// Draws a message with its blanks: what is filled in and what is missing are marked. Attributes,
/// never markup: the words are anybody's.
pub fn show_message(label: &gtk::Label, message: &[Part]) {
    let mut text = String::new();
    let attributes = gtk::pango::AttrList::new();
    for part in message {
        let start = text.len() as u32;
        let (piece, alpha) = match part {
            Part::Text(t) => (t.clone(), None),
            Part::Filled(t) => (t.clone(), Some(12000)),
            Part::Blank(name) => (format!("{{{name}}}"), Some(24000)),
        };
        // A description can be one line of any length: the preview shows its start.
        text.push_str(&cut(&piece, 4_000));
        if let Some(alpha) = alpha {
            let mut shade = gtk::pango::AttrColor::new_background(0xffff, 0x6b00, 0x1a00);
            shade.set_start_index(start);
            shade.set_end_index(text.len() as u32);
            attributes.insert(shade);
            let mut light = gtk::pango::AttrInt::new_background_alpha(alpha);
            light.set_start_index(start);
            light.set_end_index(text.len() as u32);
            attributes.insert(light);
        }
    }
    label.set_text(&text);
    label.set_attributes(Some(&attributes));
}

pub fn message_label() -> gtk::Label {
    let l = label("");
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_selectable(true);
    l.set_natural_wrap_mode(gtk::NaturalWrapMode::Word);
    l.set_widget_name("sy-preview");
    l.add_css_class("sy-writing");
    l
}

/// The default agent, then the kinds a template may have; the template's own kind is always one of them.
fn agent_choices(state: &AppState, current: Option<Kind>) -> Vec<Option<Kind>> {
    let kinds = agent_kinds::offered(state);
    let kinds = current.map_or(kinds.clone(), |kind| with_kind(kinds, kind));
    std::iter::once(None)
        .chain(kinds.into_iter().map(Some))
        .collect()
}

/// "Claude Code", "Default agent" and the like need no words of their own.
fn agent_choice(agent: Option<Kind>) -> &'static str {
    agent.map_or("Default agent", agent_kind_label)
}

fn row_name<W: IsA<gtk::Widget>>(widget: W, name: &str) -> W {
    widget.set_widget_name(name);
    widget
}

type Edited = Rc<dyn Fn(Template)>;

pub struct Editor {
    pub root: gtk::Box,
    shown: RefCell<Option<Template>>,
    /// Set while code writes into the widgets.
    filling: Cell<bool>,
    edited: RefCell<Option<Edited>>,
    name: adw::EntryRow,
    colors: Vec<(&'static str, gtk::ToggleButton)>,
    agent: adw::ComboRow,
    computer: adw::ComboRow,
    computers: RefCell<Vec<String>>,
    workspace: adw::ComboRow,
    repo: adw::ComboRow,
    repos: RefCell<Vec<String>>,
    base: adw::EntryRow,
    pattern: adw::EntryRow,
    folder: adw::EntryRow,
    remote: adw::ComboRow,
    remote_known: Cell<bool>,
    /// What the list of agents offers: "Default agent" (None) and every kind.
    agents: RefCell<Vec<Option<Kind>>>,
    prompt: gtk::TextView,
    hint: gtk::Label,
    chips: gtk::Box,
    preview_title: gtk::Label,
    preview: gtk::Label,
}

impl Editor {
    pub fn new(ctx: &Rc<Ctx>) -> Rc<Editor> {
        let root = pref_page_box();
        let what = group("", "");
        let name = row_name(entry_row("Name", ""), "sy-template-name");
        what.add(&name);
        let color_row = adw::ActionRow::new();
        color_row.set_title("Colour");
        let swatches = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        swatches.set_valign(gtk::Align::Center);
        let mut colors: Vec<(&'static str, gtk::ToggleButton)> = vec![];
        for color in
            std::iter::once("grey").chain(COLORS.iter().map(|c| c.1).filter(|c| *c != "grey"))
        {
            let dot = swatch(&format!("sy-project-{color}"));
            dot.add_css_class("sy-swatch-large");
            dot.set_halign(gtk::Align::Center);
            let button = gtk::ToggleButton::new();
            button.set_child(Some(&dot));
            button.add_css_class("flat");
            button.add_css_class("sy-swatch-button");
            button.set_tooltip_text(Some(color));
            button.update_property(&[gtk::accessible::Property::Label(color)]);
            if let Some((_, first)) = colors.first() {
                button.set_group(Some(first));
            }
            swatches.append(&button);
            colors.push((color, button));
        }
        color_row.add_suffix(&swatches);
        what.add(&color_row);
        root.append(&what);

        let place = group("", "");
        // Filled with the kinds Core offers when a template is shown.
        let agent = row_name(combo_row("Agent", &[], 0), "sy-template-agent");
        let computer = row_name(combo_row("Computer", &[], 0), "sy-template-computer");
        let workspace = row_name(
            combo_row(
                "Workspace",
                &[
                    "Repo and worktree",
                    "Existing folder",
                    "Empty scratch folder",
                ],
                0,
            ),
            "sy-template-workspace",
        );
        let repo = row_name(combo_row("Repository", &[], 0), "sy-template-repo");
        repo.set_use_markup(false);
        let base = entry_row("Base branch (default: the repository's)", "");
        let pattern = entry_row("Branch pattern, such as fix/{ticket}-{title}", "");
        pattern.set_use_markup(false);
        let folder = row_name(entry_row("Folder", ""), "sy-template-folder");
        add_folder_button(&folder, &root);
        let remote = combo_row("Remote control", &["As in Settings", "On", "Off"], 0);
        for row in [
            agent.upcast_ref::<gtk::Widget>(),
            computer.upcast_ref(),
            workspace.upcast_ref(),
            repo.upcast_ref(),
            base.upcast_ref(),
            pattern.upcast_ref(),
            folder.upcast_ref(),
            remote.upcast_ref(),
        ] {
            place.add(row);
        }
        let choose = icon_button("folder-open-symbolic", "Choose another repository");
        repo.add_suffix(&choose);
        root.append(&place);

        let message = group("First message", "");
        let prompt = gtk::TextView::new();
        prompt.set_widget_name("sy-template-prompt");
        prompt.set_wrap_mode(gtk::WrapMode::WordChar);
        prompt.set_top_margin(8);
        prompt.set_bottom_margin(8);
        prompt.set_left_margin(10);
        prompt.set_right_margin(10);
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&prompt));
        scroller.set_min_content_height(130);
        scroller.set_max_content_height(360);
        scroller.set_propagate_natural_height(true);
        let frame = gtk::Frame::new(None);
        frame.set_child(Some(&scroller));
        message.add(&frame);
        root.append(&message);
        let hint = dim_label(
            "Write {a name} in braces to get a blank that is asked for at the start. {ticket}, {title}, {link}, {description} and {pull request} are filled from a ticket.",
        );
        hint.set_wrap(true);
        hint.add_css_class("caption");
        let chips = wrap_box(6, 4);
        chips.set_widget_name("sy-template-blanks");
        let preview_title = dim_label("Preview with sample values");
        preview_title.add_css_class("caption-heading");
        let preview = message_label();
        root.append(&hint);
        root.append(&chips);
        root.append(&preview_title);
        root.append(&preview);

        let editor = Rc::new(Editor {
            root,
            shown: RefCell::new(None),
            filling: Cell::new(false),
            edited: RefCell::new(None),
            name,
            colors,
            agent,
            computer,
            computers: RefCell::default(),
            workspace,
            repo,
            repos: RefCell::default(),
            base,
            pattern,
            folder,
            remote,
            remote_known: Cell::new(false),
            agents: RefCell::default(),
            prompt,
            hint,
            chips,
            preview_title,
            preview,
        });
        editor.wire(ctx, &choose);
        editor
    }

    pub fn connect_edited(&self, edited: impl Fn(Template) + 'static) {
        *self.edited.borrow_mut() = Some(Rc::new(edited));
    }

    fn wire(self: &Rc<Self>, _ctx: &Rc<Ctx>, choose: &gtk::Button) {
        let changed = {
            let weak = Rc::downgrade(self);
            move || {
                if let Some(editor) = weak.upgrade() {
                    editor.read();
                }
            }
        };
        for entry in [&self.name, &self.base, &self.pattern, &self.folder] {
            let changed = changed.clone();
            entry.connect_changed(move |_| changed());
        }
        for combo in [
            &self.agent,
            &self.computer,
            &self.workspace,
            &self.repo,
            &self.remote,
        ] {
            let changed = changed.clone();
            combo.connect_selected_notify(move |_| changed());
        }
        for (_, button) in &self.colors {
            let changed = changed.clone();
            button.connect_toggled(move |b| {
                if b.is_active() {
                    changed();
                }
            });
        }
        self.prompt.buffer().connect_changed(move |_| changed());
        let weak = Rc::downgrade(self);
        choose.connect_clicked(move |button| {
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Choose a git repository");
            let window = button.root().and_then(|r| r.downcast::<gtk::Window>().ok());
            let weak = weak.clone();
            dialog.select_folder(
                window.as_ref(),
                gtk::gio::Cancellable::NONE,
                move |result| {
                    let path = result.ok().and_then(|f| f.path());
                    if let (Some(editor), Some(path)) = (weak.upgrade(), path) {
                        editor.choose_repo(&path.to_string_lossy());
                    }
                },
            );
        });
    }

    /// A repository that is not among the known ones, picked by the owner.
    fn choose_repo(&self, path: &str) {
        let Some(mut template) = self.shown.borrow().clone() else {
            return;
        };
        template.repo_path = Some(path.to_string());
        self.fill_repos(&template, &self.known_repos());
        self.publish(template);
    }

    fn known_repos(&self) -> Vec<String> {
        self.repos.borrow().iter().skip(1).cloned().collect()
    }

    /// The widgets as a template; fields that have no widget on show keep what they were.
    fn read(&self) {
        if self.filling.get() {
            return;
        }
        let Some(mut t) = self.shown.borrow().clone() else {
            return;
        };
        let some = |text: gtk::glib::GString| Some(text.to_string()).filter(|s| !s.is_empty());
        t.name = self.name.text().to_string();
        if let Some((color, _)) = self.colors.iter().find(|(_, b)| b.is_active()) {
            t.color = color.to_string();
        }
        t.agent = self
            .agents
            .borrow()
            .get(self.agent.selected() as usize)
            .copied()
            .flatten();
        if let Some(host) = self
            .computers
            .borrow()
            .get(self.computer.selected() as usize)
        {
            t.host = Some(host.clone()).filter(|h| h != LOCAL_HOST);
        }
        let was = t.workspace;
        t.workspace = WORKSPACES[self.workspace.selected().min(2) as usize];
        if t.workspace != was {
            // A repository is no folder to work in, and the other way round.
            t.repo_path = None;
        } else if t.workspace == WorkspaceKind::Worktree {
            let at = self.repo.selected() as usize;
            if let Some(path) = self.repos.borrow().get(at) {
                t.repo_path = Some(path.clone()).filter(|p| !p.is_empty());
            }
        } else if t.workspace == WorkspaceKind::Folder {
            t.repo_path = some(self.folder.text());
        }
        t.base_branch = some(self.base.text());
        t.branch_pattern = some(self.pattern.text());
        if self.remote_known.get() {
            t.remote_control = REMOTE[self.remote.selected().min(2) as usize];
        }
        t.first_prompt = text_of(&self.prompt);
        if t.workspace != was {
            self.filling.set(true);
            self.folder.set_text("");
            self.fill_repos(&t, &self.known_repos());
            self.filling.set(false);
        }
        self.publish(t);
    }

    fn publish(&self, template: Template) {
        if self.shown.borrow().as_ref() == Some(&template) {
            return;
        }
        *self.shown.borrow_mut() = Some(template.clone());
        self.draw(&template);
        let edited = self.edited.borrow().clone();
        if let Some(edited) = edited {
            edited(template);
        }
    }

    /// What depends on the fields: which rows show, the blanks and the preview.
    fn draw(&self, t: &Template) {
        self.repo
            .set_visible(t.workspace == WorkspaceKind::Worktree);
        self.base
            .set_visible(t.workspace == WorkspaceKind::Worktree);
        self.pattern
            .set_visible(t.workspace == WorkspaceKind::Worktree);
        self.folder
            .set_visible(t.workspace == WorkspaceKind::Folder);
        self.remote.set_visible(
            self.remote_known.get()
                && t.agent
                    .is_none_or(|k| agent_kinds::can(k, "remote_control")),
        );
        let pattern = t.branch_pattern.as_deref().unwrap_or("");
        let blanks = blank_names(&format!("{}\n{pattern}", t.first_prompt));
        clear_box(&self.chips);
        for blank in &blanks {
            self.chips.append(&chip(blank, ""));
        }
        self.chips.set_visible(!blanks.is_empty());
        self.hint.set_visible(blanks.is_empty());
        self.preview_title.set_visible(!t.first_prompt.is_empty());
        self.preview.set_visible(!t.first_prompt.is_empty());
        show_message(&self.preview, &parts(&t.first_prompt, &samples()));
    }

    fn fill_repos(&self, t: &Template, known: &[String]) {
        let mut paths = vec![String::new()];
        paths.extend(known.iter().cloned());
        let own = t.repo_path.clone().unwrap_or_default();
        if t.workspace == WorkspaceKind::Worktree && !paths.contains(&own) {
            paths.push(own.clone());
        }
        let shown: Vec<&str> = paths
            .iter()
            .map(|p| if p.is_empty() { NO_REPO } else { p })
            .collect();
        let at = paths.iter().position(|p| *p == own).unwrap_or(0);
        let filling = self.filling.replace(true);
        *self.repos.borrow_mut() = paths.clone();
        self.repo.set_model(Some(&string_list(&shown)));
        self.repo.set_selected(at as u32);
        self.filling.set(filling);
    }

    fn fill_lists(&self, t: &Template, state: &AppState) {
        let known: Vec<String> = state.repos.iter().map(|r| r.path.clone()).collect();
        let mut hosts: Vec<String> = state.hosts.iter().map(|h| h.name.clone()).collect();
        if !hosts.iter().any(|n| n == LOCAL_HOST) {
            hosts.insert(0, LOCAL_HOST.to_string());
        }
        let own = t.host.clone().unwrap_or_else(|| LOCAL_HOST.to_string());
        let missing = !hosts.contains(&own);
        if missing {
            hosts.push(own.clone());
        }
        let shown: Vec<String> = hosts
            .iter()
            .map(|h| match missing && *h == own {
                true => format!("{h} (not found)"),
                false => h.clone(),
            })
            .collect();
        let filling = self.filling.replace(true);
        let at = hosts.iter().position(|h| *h == own).unwrap_or(0);
        *self.computers.borrow_mut() = hosts;
        let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
        self.computer.set_model(Some(&string_list(&shown)));
        self.computer.set_selected(at as u32);
        self.fill_repos(t, &known);
        let agents = agent_choices(state, t.agent);
        let names: Vec<&str> = agents.iter().map(|a| agent_choice(*a)).collect();
        self.agent.set_model(Some(&string_list(&names)));
        let at = agents.iter().position(|a| *a == t.agent).unwrap_or(0);
        *self.agents.borrow_mut() = agents;
        self.agent.set_selected(at as u32);
        self.filling.set(filling);
    }

    /// Puts the template into the widgets. Nothing is written when it is on show already, so the
    /// cursor stays where the owner has it.
    pub fn show(&self, t: &Template, state: &AppState) {
        let known: Vec<String> = state.repos.iter().map(|r| r.path.clone()).collect();
        let hosts_known = self.computers.borrow().len();
        let same = self.shown.borrow().as_ref() == Some(t)
            && self.known_repos().iter().take(known.len()).eq(known.iter())
            && hosts_known >= state.hosts.len().max(1)
            && self.remote_known.get() == state.remote_control_known
            && *self.agents.borrow() == agent_choices(state, t.agent);
        if same {
            return;
        }
        self.filling.set(true);
        self.remote_known.set(state.remote_control_known);
        let was = self.shown.borrow().clone();
        *self.shown.borrow_mut() = Some(t.clone());
        if was.as_ref() != Some(t) {
            let set = |entry: &adw::EntryRow, text: &str| {
                if entry.text() != text {
                    entry.set_text(text);
                }
            };
            set(&self.name, &t.name);
            set(&self.base, t.base_branch.as_deref().unwrap_or(""));
            set(&self.pattern, t.branch_pattern.as_deref().unwrap_or(""));
            let folder = match t.workspace {
                WorkspaceKind::Folder => t.repo_path.as_deref().unwrap_or(""),
                _ => "",
            };
            set(&self.folder, folder);
            if text_of(&self.prompt) != t.first_prompt {
                set_text(&self.prompt, &t.first_prompt);
            }
            for (color, button) in &self.colors {
                // A colour of a newer app is kept: no button is pressed for it.
                button.set_active(*color == t.color);
            }
            let at = |found: Option<usize>| found.unwrap_or(0) as u32;
            self.agent
                .set_selected(at(self.agents.borrow().iter().position(|a| *a == t.agent)));
            self.workspace
                .set_selected(at(WORKSPACES.iter().position(|w| *w == t.workspace)));
            self.remote
                .set_selected(at(REMOTE.iter().position(|r| *r == t.remote_control)));
        }
        self.fill_lists(t, state);
        self.filling.set(false);
        self.draw(t);
    }
}
