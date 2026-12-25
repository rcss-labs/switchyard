//! One item of the inbox as its source shows it: what it is, its facts, then section by section.

use crate::ctx::{Ctx, UiCommand};
use crate::item_actions::ActionsUi;
use crate::markdown_view;
use crate::ready_card::ReadyCard;
use crate::util::*;
use adw::prelude::*;
use app_core::state::{AppState, Reading};
use app_core::viewmodel::*;
use chrono::{DateTime, Utc};
use gtk::{glib, pango};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use switchyard_proto::*;

pub struct ItemView {
    pub root: gtk::ScrolledWindow,
    /// What stands above the comment field, and what below it.
    page: gtk::Box,
    rest: gtk::Box,
    changing: Rc<ActionsUi>,
    /// "Ready for an agent?"; never rebuilt, for the same reason.
    ready: Rc<ReadyCard>,
    /// Turns while the item is read; apart from the page, which it must not rebuild.
    spinner: gtk::Spinner,
    ctx: Rc<Ctx>,
    shown: RefCell<Option<String>>,
    /// Sections the owner opened or closed, by item and title.
    opened: Rc<RefCell<HashMap<(String, String), bool>>>,
}

/// The CSS class of a chip.
pub fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Info => "sy-tone-info",
        Tone::Good => "sy-tone-good",
        Tone::Bad => "sy-tone-bad",
        Tone::Attention => "sy-tone-attention",
        Tone::Neutral => "sy-tone-neutral",
    }
}

pub fn tone_chip(chip_of: &ItemChip) -> gtk::Label {
    let l = chip(&chip_of.text, tone_class(chip_of.tone));
    l.set_ellipsize(pango::EllipsizeMode::End);
    l.set_max_width_chars(28);
    l
}

/// The mark of an alarm or a cost, beside the service's name. A cloud: the app carries no logo.
pub fn aws_icon() -> gtk::Image {
    let icon = gtk::Image::from_icon_name("weather-overcast-symbolic");
    icon.set_widget_name("sy-aws-icon");
    icon.add_css_class("dim-label");
    icon
}

/// "DEMO-142", "#57", "#4812"; a Slack message has an address, not a number, and an alarm or a cost
/// has nothing a person knows it by.
pub fn item_number(item: &SourceItem) -> Option<String> {
    if matches!(item.source, SourceKind::Slack | SourceKind::Aws) {
        return None;
    }
    let id = readable_id(item);
    Some(id.rfind('#').map_or(&*id, |at| &id[at..]).to_string())
}

fn find(widget: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if widget.widget_name() == name {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(found) = find(&c, name) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

fn text_rtl(text: &str) -> gtk::TextDirection {
    match app_core::markdown::is_rtl(text) {
        true => gtk::TextDirection::Rtl,
        false => gtk::TextDirection::Ltr,
    }
}

/// Plain outside text that wraps and can be copied.
fn words(text: &str) -> gtk::Label {
    let l = label(text);
    l.set_wrap(true);
    l.set_wrap_mode(pango::WrapMode::WordChar);
    l.set_selectable(true);
    l.set_direction(text_rtl(text));
    l
}

impl ItemView {
    pub fn new(ctx: Rc<Ctx>) -> ItemView {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 14);
        let rest = gtk::Box::new(gtk::Orientation::Vertical, 14);
        let changing = ActionsUi::new(ctx.clone());
        let column = gtk::Box::new(gtk::Orientation::Vertical, 14);
        column.append(&page);
        let ready = ReadyCard::new(ctx.clone());
        column.append(&ready.root);
        column.append(&changing.writing);
        column.append(&rest);
        let clamp = adw::Clamp::new();
        clamp.set_maximum_size(760);
        clamp.set_tightening_threshold(700);
        clamp.set_child(Some(&column));
        clamp.set_margin_top(16);
        clamp.set_margin_bottom(32);
        clamp.set_margin_start(20);
        clamp.set_margin_end(20);
        let root = scrolled(&clamp);
        // A click on a paragraph must not move the page.
        if let Some(viewport) = root.child().and_downcast::<gtk::Viewport>() {
            viewport.set_scroll_to_focus(false);
        }
        let spinner = gtk::Spinner::new();
        spinner.set_tooltip_text(Some("Reading the item"));
        ItemView {
            root,
            page,
            rest,
            changing,
            ready,
            spinner,
            ctx,
            shown: RefCell::new(None),
            opened: Rc::default(),
        }
    }

    pub fn changing(&self) -> &Rc<ActionsUi> {
        &self.changing
    }

    /// What is typed or on its way changed, or the connection did.
    pub fn sync_actions(&self) {
        self.changing.sync();
    }

    /// What is typed next is not meant for another item.
    pub fn keyboard_away(&self) {
        self.changing.keyboard_away();
        self.ready.keyboard_away();
    }

    /// The check of the item on screen; `read`: the item is read, so its check may be asked for.
    pub fn sync_ready(&self, item: &SourceItem, state: &AppState, read: bool) {
        if read {
            self.ready.look(item, state);
        }
        self.ready.show(item, state);
    }

    pub fn set_reading(&self, reading: bool) {
        self.spinner.set_visible(reading);
        self.spinner.set_spinning(reading);
    }

    /// Draws the item. The same item keeps its place; another one starts at its top.
    pub fn show(&self, item: &SourceItem, reading: Option<&Reading>, settings: Option<&Settings>) {
        let same = self.shown.borrow().as_deref() == Some(item.id.as_str());
        *self.shown.borrow_mut() = Some(item.id.clone());
        let place = if same {
            self.root.vadjustment().value()
        } else {
            0.0
        };
        // The keyboard stays on the button it was on.
        let focused = same.then(|| self.focused_name()).flatten();
        // The spinner is moved to the new header, not made again.
        if let Some(parent) = self.spinner.parent().and_downcast::<gtk::Box>() {
            parent.remove(&self.spinner);
        }
        clear_box(&self.page);
        clear_box(&self.rest);
        let detail = item.detail.clone().unwrap_or_default();
        let base = link_base(item.source, settings);

        self.page.append(&self.header(item, &detail, settings));
        self.page.append(&title(item, &detail));
        self.page.append(&chips(item, &detail));
        if !detail.facts.is_empty() {
            self.page.append(&facts(&detail.facts));
        }
        if let Some(changes) = changes(item, reading) {
            self.page.append(&changes);
        }
        self.page.append(&self.actions(item));
        if let Some(error) = reading.and_then(|r| r.error.as_deref()) {
            self.rest.append(&self.source_error(&item.id, error));
        }
        if let Some(banner) = detail
            .digest
            .as_ref()
            .and_then(|d| self.digest(&item.id, d))
        {
            self.rest.append(&banner);
        }
        if detail.sections.is_empty() {
            // Not read whole yet, or an older Core: what the list has.
            if !item.body.trim().is_empty() {
                let body = markdown_view::view(&item.body);
                body.set_margin_top(6);
                self.rest.append(&body);
            }
        }
        for section in &detail.sections {
            self.rest.append(&self.section(item, section, base));
        }
        if let Some(widget) = focused.and_then(|name| find(self.page.upcast_ref(), &name)) {
            widget.grab_focus();
        }
        let adjustment = self.root.vadjustment();
        adjustment.set_value(place);
        if place > 0.0 {
            glib::idle_add_local_once(move || adjustment.set_value(place));
        }
    }

    /// The name of the widget of the page that has the keyboard.
    fn focused_name(&self) -> Option<String> {
        let mut at = self.page.root()?.focus()?;
        if !at.is_ancestor(&self.page) {
            return None;
        }
        while !at.widget_name().starts_with("sy-") {
            at = at.parent()?;
        }
        Some(at.widget_name().to_string())
    }

    fn header(
        &self,
        item: &SourceItem,
        detail: &ItemDetail,
        settings: Option<&Settings>,
    ) -> gtk::Box {
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let mut kind = source_kind_label(item.source).to_string();
        if !detail.type_label.is_empty() {
            kind = format!("{kind} \u{b7} {}", detail.type_label);
        }
        if item.source == SourceKind::Aws {
            header.append(&aws_icon());
        }
        let kind = dim_label(&kind);
        kind.set_ellipsize(pango::EllipsizeMode::End);
        header.append(&kind);
        if let Some(number) = item_number(item) {
            let key = label(&number);
            key.add_css_class("sy-key");
            key.set_selectable(true);
            key.set_ellipsize(pango::EllipsizeMode::Middle);
            header.append(&key);
        }
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);
        header.append(&self.spinner);
        if let Some(link) = item_link(item, settings) {
            let open = gtk::Button::new();
            let content = adw::ButtonContent::new();
            content.set_icon_name("adw-external-link-symbolic");
            content.set_label(&link.label);
            open.set_child(Some(&content));
            open.add_css_class("flat");
            open.set_widget_name("sy-item-open");
            open.set_tooltip_text(Some(&link.url));
            open.connect_clicked(move |_| open_uri(&link.url));
            header.append(&open);
        }
        header
    }

    fn actions(&self, item: &SourceItem) -> gtk::Box {
        let actions = wrap_box(8, 8);
        match &item.session_id {
            Some(session) => {
                let open = gtk::Button::with_label("Open agent");
                let (ctx, session) = (self.ctx.clone(), session.clone());
                open.connect_clicked(move |_| {
                    ctx.command(UiCommand::OpenAgent(session.clone(), None))
                });
                actions.append(&open);
            }
            None => {
                let send = gtk::Button::with_label("Send to agent");
                send.add_css_class("suggested-action");
                let (ctx, id) = (self.ctx.clone(), item.id.clone());
                send.connect_clicked(move |_| ctx.command(UiCommand::SendToAgent(id.clone())));
                actions.append(&send);
            }
        }
        let changes = self.changing.show(item);
        // "Done" puts the item away too: two buttons for that would only make the owner ask which.
        let done = changes.iter().any(|w| w.widget_name() == "sy-act-done");
        for button in changes {
            actions.append(&button);
        }
        if !item.dismissed && !done {
            let dismiss = gtk::Button::with_label("Dismiss");
            let (ctx, id) = (self.ctx.clone(), item.id.clone());
            dismiss.connect_clicked(move |_| {
                let ctx2 = ctx.clone();
                ctx.call::<Value>(method::INBOX_DISMISS, json!({"id": id}), move |r| {
                    ctx2.handle(r, |_| {})
                });
            });
            actions.append(&dismiss);
        }
        actions
    }

    fn source_error(&self, id: &str, error: &str) -> gtk::Box {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.set_widget_name("sy-item-error");
        line.add_css_class("sy-quiet-line");
        line.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
        let text = words(error);
        text.set_hexpand(true);
        line.append(&text);
        let again = gtk::Button::with_label("Try again");
        again.add_css_class("flat");
        again.set_valign(gtk::Align::Center);
        let (ctx, id) = (self.ctx.clone(), id.to_string());
        again.connect_clicked(move |_| ctx.controller.open_item(&id));
        line.append(&again);
        line
    }

    fn digest(&self, id: &str, digest: &Digest) -> Option<gtk::Box> {
        let banner = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        banner.set_widget_name("sy-item-digest");
        banner.add_css_class("sy-digest");
        match digest.state {
            DigestState::Ready => return None,
            DigestState::Working => {
                banner.add_css_class("working");
                let spinner = gtk::Spinner::new();
                spinner.set_spinning(true);
                banner.append(&spinner);
                let text = words("Summarizing\u{2026}");
                text.set_hexpand(true);
                banner.append(&text);
            }
            DigestState::Failed => {
                banner.add_css_class("failed");
                banner.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
                let problem = digest.problem.as_deref().unwrap_or("it did not say why");
                let text = words(&format!("No summary. {problem}"));
                text.set_hexpand(true);
                banner.append(&text);
                let again = gtk::Button::with_label("Try again");
                again.set_valign(gtk::Align::Center);
                let (ctx, id) = (self.ctx.clone(), id.to_string());
                again.connect_clicked(move |_| ctx.controller.retry_digest(&id));
                banner.append(&again);
            }
        }
        Some(banner)
    }

    fn section(&self, item: &SourceItem, section: &ItemSection, jira_base: &str) -> gtk::Box {
        let outer = gtk::Box::new(gtk::Orientation::Vertical, 10);
        outer.set_widget_name("sy-section");
        outer.add_css_class("sy-section");

        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let name = label(&section.title);
        name.add_css_class("sy-section-title");
        name.set_wrap(true);
        heading.append(&name);
        if let Some(count) = &section.count {
            let count = chip(count, "sy-tone-neutral");
            heading.append(&count);
        }

        let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
        if let Some(markdown) = &section.markdown {
            body.append(&markdown_view::view(markdown));
        }
        if !section.links.is_empty() {
            let state = self.ctx.controller.snapshot();
            let give = state
                .has(switchyard_proto::CAPABILITY_BUNDLES)
                .then_some((&self.ctx, item.id.as_str()));
            body.append(&links(&section.links, item.source, jira_base, give));
        }
        if !section.comments.is_empty() {
            body.append(&comments(&section.comments));
        }
        if let Some(note) = &section.note {
            let note = words(note);
            note.add_css_class("dim-label");
            note.add_css_class("caption");
            body.append(&note);
        }

        // Every section folds; one that Core marks starts closed.
        let key = (item.id.clone(), section.title.clone());
        let open = self
            .opened
            .borrow()
            .get(&key)
            .copied()
            .unwrap_or(!section.collapsed);
        let arrow = gtk::Image::from_icon_name(arrow_icon(open));
        heading.prepend(&arrow);
        let toggle = gtk::ToggleButton::new();
        toggle.set_child(Some(&heading));
        toggle.set_active(open);
        toggle.add_css_class("flat");
        toggle.add_css_class("sy-section-toggle");
        toggle.set_halign(gtk::Align::Start);
        toggle.set_widget_name("sy-section-toggle");
        body.set_visible(open);
        let (opened, shown) = (self.opened.clone(), body.clone());
        toggle.connect_toggled(move |t| {
            let open = t.is_active();
            opened.borrow_mut().insert(key.clone(), open);
            arrow.set_icon_name(Some(arrow_icon(open)));
            shown.set_visible(open);
        });
        outer.append(&toggle);
        outer.append(&body);
        outer
    }
}

fn arrow_icon(open: bool) -> &'static str {
    match open {
        true => "pan-down-symbolic",
        false => "pan-end-symbolic",
    }
}

fn title(item: &SourceItem, detail: &ItemDetail) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let title = words(&item.title);
    title.set_widget_name("sy-item-title");
    title.add_css_class("sy-item-title");
    column.append(&title);
    if let Some(subtitle) = &detail.subtitle {
        let subtitle = words(subtitle);
        subtitle.add_css_class("dim-label");
        column.append(&subtitle);
    }
    column
}

fn chips(item: &SourceItem, detail: &ItemDetail) -> gtk::Box {
    let row = wrap_box(6, 6);
    for chip_of in &detail.chips {
        row.append(&tone_chip(chip_of));
    }
    // An older Core sends no chips; a Slack status says only how the message got here.
    if item.detail.is_none() && !matches!(item.source, SourceKind::Slack | SourceKind::Aws) {
        row.append(&chip(&item.status, "sy-tone-neutral"));
    }
    if item.dismissed {
        row.append(&chip("Dismissed", "sy-tone-neutral"));
    }
    row.set_visible(row.first_child().is_some());
    row
}

fn facts(facts: &[ItemFact]) -> gtk::Box {
    let row = wrap_box(28, 10);
    row.set_widget_name("sy-facts");
    row.add_css_class("sy-facts");
    for fact in facts {
        let pair = gtk::Box::new(gtk::Orientation::Vertical, 1);
        let name = dim_label(&fact.label);
        name.add_css_class("caption");
        pair.append(&name);
        let value = words(&fact.text);
        value.set_max_width_chars(34);
        value.set_width_chars(fact.text.chars().count().clamp(1, 12) as i32);
        pair.append(&value);
        row.append(&pair);
    }
    row
}

/// What is new since the owner last looked, kept although opening marked the item seen.
fn changes(item: &SourceItem, reading: Option<&Reading>) -> Option<gtk::Box> {
    let changes = reading
        .map(|r| &r.changes)
        .filter(|c| !c.is_empty())
        .unwrap_or(&item.changes);
    if changes.is_empty() {
        return None;
    }
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    column.set_widget_name("sy-changes");
    column.add_css_class("sy-changes");
    let heading = label("Changed since you last looked");
    heading.add_css_class("caption-heading");
    column.append(&heading);
    for change in changes {
        column.append(&words(change));
    }
    Some(column)
}

/// Subtasks, linked issues, checks, attachments: one row each.
fn links(
    links: &[ItemLink],
    source: SourceKind,
    jira_base: &str,
    give: Option<(&Rc<Ctx>, &str)>,
) -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let mut urls = Vec::new();
    for link in links {
        let url = link
            .url
            .clone()
            .filter(|u| safe_link_url(u, Some(source), jira_base));
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        line.add_css_class("sy-link-row");
        if let Some(key) = &link.key {
            let key = label(key);
            key.add_css_class("sy-key");
            key.add_css_class("caption");
            key.set_ellipsize(pango::EllipsizeMode::Middle);
            key.set_width_chars(key.text().chars().count().min(14) as i32);
            line.append(&key);
        }
        let title = label(&link.title);
        title.set_wrap(true);
        title.set_wrap_mode(pango::WrapMode::WordChar);
        title.set_hexpand(true);
        title.set_direction(text_rtl(&link.title));
        line.append(&title);
        if let Some(chip_of) = &link.chip {
            line.append(&tone_chip(chip_of));
        }
        if let Some((ctx, item)) = give.filter(|_| source == SourceKind::Jira) {
            let attachment = link.attachment_id.as_deref();
            if let Some(attachment) =
                attachment.filter(|_| app_core::bundles::is_bundle(&link.title))
            {
                line.append(&give_bundle(ctx, item, attachment));
            }
        }
        let icon = gtk::Image::from_icon_name("adw-external-link-symbolic");
        icon.add_css_class("dim-label");
        // Kept without an address too, so that the chips of all rows stand in one line.
        icon.set_opacity(if url.is_some() { 1.0 } else { 0.0 });
        line.append(&icon);
        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&line));
        row.set_activatable(url.is_some());
        row.set_focusable(url.is_some());
        row.set_tooltip_text(url.as_deref());
        list.append(&row);
        urls.push(url);
    }
    list.connect_row_activated(move |_, row| {
        if let Some(Some(url)) = usize::try_from(row.index()).ok().and_then(|i| urls.get(i)) {
            open_uri(url);
        }
    });
    list
}

/// "Give its bundle": which agent gets an attachment of a ticket, the one working on it first.
fn give_bundle(ctx: &Rc<Ctx>, item: &str, attachment: &str) -> gtk::MenuButton {
    let button = gtk::MenuButton::new();
    button.set_widget_name("sy-give-bundle");
    button.set_label("Give its bundle");
    button.add_css_class("flat");
    button.set_valign(gtk::Align::Center);
    let popover = gtk::Popover::new();
    button.set_popover(Some(&popover));
    let (ctx, item, attachment) = (Rc::downgrade(ctx), item.to_string(), attachment.to_string());
    // The agents of the moment the owner asks, not of when the ticket was drawn.
    popover.connect_show(move |popover| {
        let Some(ctx) = ctx.upgrade() else { return };
        let state = ctx.controller.snapshot();
        let mut agents: Vec<&Session> = state
            .agents
            .values()
            .filter(|s| !matches!(s.state, SessionState::Done | SessionState::Failed))
            .collect();
        agents.sort_by_key(|s| {
            (
                s.source_item_id.as_deref() != Some(item.as_str()),
                app_core::viewmodel::agent_title(s, &state),
            )
        });
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        if agents.is_empty() {
            list.append(&label("No agent is at work."));
        }
        for agent in agents {
            let name = app_core::viewmodel::agent_title(agent, &state);
            let choose = gtk::Button::with_label(&app_core::pulls::cut(&name, 60));
            choose.set_widget_name(&format!("sy-give-{}", agent.id));
            choose.add_css_class("flat");
            let (ctx, item, attachment) = (Rc::downgrade(&ctx), item.clone(), attachment.clone());
            let (id, popover) = (agent.id.clone(), popover.downgrade());
            choose.connect_clicked(move |_| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
                if let Some(ctx) = ctx.upgrade() {
                    ctx.controller.bundle_from_ticket(&id, &item, &attachment);
                    ctx.command(UiCommand::OpenAgent(
                        id.clone(),
                        Some(app_core::panel::Panel::Bundles),
                    ));
                }
            });
            list.append(&choose);
        }
        popover.set_child(Some(&list));
    });
    button
}

fn comments(comments: &[ItemComment]) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let sizes: Vec<usize> = comments.iter().map(|c| c.markdown.len()).collect();
    let comments = comments.to_vec();
    let holder = column.downgrade();
    markdown_view::in_parts(&column, comments.len(), move |from| {
        let end = markdown_view::part_end(&sizes, from, 50);
        let now = Utc::now();
        if let Some(holder) = holder.upgrade() {
            for (i, comment) in comments.iter().enumerate().take(end).skip(from) {
                if i > 0 {
                    let line = gtk::Separator::new(gtk::Orientation::Horizontal);
                    markdown_view::append_part(&holder, &line);
                }
                markdown_view::append_part(&holder, &comment_view(comment, now));
            }
        }
        end
    });
    column
}

fn comment_view(comment: &ItemComment, now: DateTime<Utc>) -> gtk::Box {
    let view = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    view.set_widget_name("sy-comment");
    view.add_css_class("sy-comment");
    let avatar = adw::Avatar::new(28, Some(&comment.author), true);
    avatar.set_valign(gtk::Align::Start);
    view.append(&avatar);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    column.set_hexpand(true);
    view.append(&column);
    // One line on one baseline: a long name or place is cut, not wrapped.
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let author = label(&comment.author);
    author.add_css_class("heading");
    author.set_ellipsize(pango::EllipsizeMode::End);
    author.set_valign(gtk::Align::Baseline);
    head.append(&author);
    if let Some(at) = comment.at {
        let time = dim_label(&relative_time(at, now));
        time.add_css_class("caption");
        time.set_valign(gtk::Align::Baseline);
        time.set_tooltip_text(Some(
            &at.with_timezone(&chrono::Local)
                .format("%e %b %Y, %H:%M")
                .to_string(),
        ));
        head.append(&time);
    }
    if let Some(chip_of) = &comment.chip {
        head.append(&tone_chip(chip_of));
    }
    if let Some(place) = &comment.place {
        let place = dim_label(place);
        place.add_css_class("caption");
        place.add_css_class("sy-mono");
        place.set_ellipsize(pango::EllipsizeMode::Start);
        place.set_selectable(true);
        place.set_valign(gtk::Align::Baseline);
        head.append(&place);
    }
    column.append(&head);
    if !comment.markdown.trim().is_empty() {
        column.append(&markdown_view::view(&comment.markdown));
    }
    if comment.marked {
        view.add_css_class("sy-marked");
        view.set_tooltip_text(Some("The message you reacted to"));
    }
    view
}
