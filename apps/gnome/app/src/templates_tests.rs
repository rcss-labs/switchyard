//! Templates where an agent is started and in Settings, against the fake Core.
//! Called from the one test that owns GTK (`runterm::tests`).

use crate::item_actions_tests::Screen;
use crate::panel_tests::{all, named};
use crate::runterm::tests::{pump_until, pump_until_idle};
use crate::templates_page::TemplatesPage;
use adw::prelude::*;
use std::rc::Rc;
use switchyard_proto::*;

fn screen() -> Screen {
    let screen = Screen::new(Default::default(), |_| {});
    screen.until("the templates", |s| {
        s.controller.snapshot().templates.loaded().is_some()
    });
    crate::tickets::sync(&screen.ctx, &screen.controller.snapshot());
    screen
}

fn row(root: &impl IsA<gtk::Widget>, name: &str) -> adw::EntryRow {
    named(root.upcast_ref(), name).downcast().unwrap()
}

fn button(root: &impl IsA<gtk::Widget>, name: &str) -> gtk::Button {
    named(root.upcast_ref(), name).downcast().unwrap()
}

fn card(dialog: &adw::Dialog, id: &str) {
    named(dialog.upcast_ref(), &format!("sy-card-{id}"))
        .downcast::<gtk::ToggleButton>()
        .unwrap()
        .set_active(true);
    pump_until_idle();
}

fn a_blank_is_asked_for_and_what_is_typed_survives_other_cards() {
    let screen = screen();
    let dialog = crate::dialogs::new_agent(&screen.ctx, &screen.window, "", Some("write-tests"));
    pump_until_idle();
    let start = button(&dialog, "sy-start");
    assert!(!start.is_sensitive(), "a blank is empty");
    row(&dialog, "sy-blank-what to test").set_text("the parser");
    assert!(start.is_sensitive());
    card(&dialog, "empty");
    assert!(start.is_sensitive());
    card(&dialog, "write-tests");
    assert_eq!(row(&dialog, "sy-blank-what to test").text(), "the parser");
    assert!(start.is_sensitive());
    card(&dialog, "find-bug");
    assert!(!start.is_sensitive());
    card(&dialog, "write-tests");
    row(&dialog, "sy-new-repo").set_text("/home/sam/code/infra");
    start.emit_clicked();
    screen.until("the agent to be asked for", |s| {
        !s.sent("sessions.create").is_empty()
    });
    let sent = &screen.sent("sessions.create")[0];
    assert!(sent["first_prompt"]
        .as_str()
        .unwrap()
        .starts_with("Write tests for the parser."));
    assert_eq!(sent["workspace"]["repo_path"], "/home/sam/code/infra");
    screen.close();
}

fn a_folder_is_asked_for_and_a_missing_computer_is_kept() {
    let screen = Screen::new(Default::default(), |data| {
        let list = data.tickets.templates.as_mut().unwrap();
        list[0].workspace = WorkspaceKind::Folder;
        list[0].host = Some("gone-box".into());
        list[0].first_prompt = "Look around.".into();
    });
    screen.until("the templates", |s| {
        s.controller.snapshot().templates.loaded().is_some()
    });
    let dialog =
        crate::dialogs::new_agent(&screen.ctx, &screen.window, "", Some("review-pull-request"));
    pump_until_idle();
    let folder = row(&dialog, "sy-new-folder");
    assert!(folder.is_visible());
    assert_eq!(folder.text(), "");
    let host: adw::ComboRow = named(dialog.upcast_ref(), "sy-new-host")
        .downcast()
        .unwrap();
    assert_eq!(
        crate::util::selected_string(&host).as_deref(),
        Some("gone-box (not found)")
    );
    folder.set_text("/srv/scripts");
    button(&dialog, "sy-start").emit_clicked();
    screen.until("the agent to be asked for", |s| {
        !s.sent("sessions.create").is_empty()
    });
    let sent = &screen.sent("sessions.create")[0];
    assert_eq!(sent["host"], "gone-box");
    assert_eq!(sent["workspace"]["path"], "/srv/scripts");
    screen.close();
}

fn settings(screen: &Screen) -> (Rc<TemplatesPage>, gtk::Window) {
    let page = TemplatesPage::new(screen.ctx.clone());
    let window = gtk::Window::new();
    window.set_default_size(1100, 700);
    window.set_child(Some(&page.root));
    window.present();
    pump_until("the page", || page.root.is_mapped());
    page.refresh(&screen.controller.snapshot());
    pump_until_idle();
    (page, window)
}

fn redraw(screen: &Screen, page: &Rc<TemplatesPage>, what: &str, mut done: impl FnMut() -> bool) {
    pump_until(what, || {
        page.refresh(&screen.controller.snapshot());
        done()
    });
    page.refresh(&screen.controller.snapshot());
    pump_until_idle();
}

fn settings_save_once_and_keep_what_is_not_saved() {
    let screen = screen();
    let (page, window) = settings(&screen);
    let count = || screen.core.data().tickets.templates.as_ref().unwrap().len();
    button(&page.root, "sy-template-add").emit_clicked();
    let save = button(&page.root, "sy-template-save");
    assert!(!save.is_sensitive(), "no name yet");
    assert!(crate::leaving::unsaved(&screen.ctx).is_empty());
    row(&page.root, "sy-template-name").set_text("Triage");
    assert_eq!(crate::leaving::unsaved(&screen.ctx).len(), 1);
    save.emit_clicked();
    save.emit_clicked();
    redraw(&screen, &page, "the template to be saved", || {
        screen.ctx.templates.borrow().list().len() == 6
    });
    assert_eq!(count(), 6);
    assert_eq!(screen.sent("templates.save").len(), 1);
    assert!(crate::leaving::unsaved(&screen.ctx).is_empty());

    // An edit is still there on a page made anew.
    row(&page.root, "sy-template-name").set_text("Triage it");
    window.destroy();
    let (page, window) = settings(&screen);
    assert_eq!(row(&page.root, "sy-template-name").text(), "Triage it");
    button(&page.root, "sy-template-revert").emit_clicked();
    assert_eq!(row(&page.root, "sy-template-name").text(), "Triage");

    // Two deletes, both undone.
    for _ in 0..2 {
        let before = count();
        button(&page.root, "sy-template-delete").emit_clicked();
        redraw(&screen, &page, "the delete", || {
            screen.ctx.templates.borrow().list().len() == before - 1
        });
    }
    for expected in [5, 6] {
        button(&page.root, "sy-template-undo").emit_clicked();
        redraw(&screen, &page, "the undo", || {
            count() == expected && screen.ctx.templates.borrow().list().len() == expected
        });
    }
    window.destroy();
    screen.close();
}

/// The repositories arrive after the editor showed the template: it must not take one of them.
fn lists_that_arrive_later_change_no_field() {
    let screen = Screen::new(Default::default(), |data| {
        data.tickets.templates.as_mut().unwrap()[0].repo_path = Some("/srv/own".into());
    });
    screen.until("the templates", |s| {
        s.controller.snapshot().templates.loaded().is_some()
    });
    crate::tickets::sync(&screen.ctx, &screen.controller.snapshot());
    let editor = crate::template_editor::Editor::new(&screen.ctx);
    let edits: Rc<std::cell::Cell<usize>> = Rc::default();
    editor.connect_edited({
        let edits = edits.clone();
        move |_| edits.set(edits.get() + 1)
    });
    let template = screen.ctx.templates.borrow().list()[0].clone();
    let mut early = screen.controller.snapshot();
    early.repos = Default::default();
    early.hosts = Default::default();
    editor.show(&template, &early);
    editor.show(&template, &screen.controller.snapshot());
    pump_until_idle();
    assert_eq!(edits.get(), 0);
    let repo: adw::ComboRow = named(editor.root.upcast_ref(), "sy-template-repo")
        .downcast()
        .unwrap();
    assert_eq!(
        crate::util::selected_string(&repo).as_deref(),
        Some("/srv/own")
    );
    screen.close();
}

/// Words of a template are anybody's: never markup.
fn braces_and_angle_brackets_are_shown_as_text() {
    let screen = Screen::new(Default::default(), |data| {
        let list = data.tickets.templates.as_mut().unwrap();
        list[0].name = "<b>Bold & new</b>".into();
        list[0].first_prompt = "<i>{a b}</i> & more".into();
    });
    screen.until("the templates", |s| {
        s.controller.snapshot().templates.loaded().is_some()
    });
    let dialog =
        crate::dialogs::new_agent(&screen.ctx, &screen.window, "", Some("review-pull-request"));
    pump_until_idle();
    let preview: gtk::Label = named(dialog.upcast_ref(), "sy-preview").downcast().unwrap();
    assert_eq!(preview.text(), "<i>{a b}</i> & more");
    assert!(!row(&dialog, "sy-blank-a b").uses_markup());
    assert!(!all(dialog.upcast_ref(), &|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text() == "<b>Bold & new</b>")
    })
    .is_empty());
    dialog.force_close();
    screen.close();
}

fn a_ticket_fills_its_blanks_and_names_the_branch() {
    let screen = Screen::new(Default::default(), |data| {
        let list = data.tickets.templates.as_mut().unwrap();
        list[0].first_prompt = "Fix {ticket}: {title}".into();
        list[0].branch_pattern = Some("fix/{ticket}".into());
    });
    screen.until("the templates", |s| {
        s.controller.snapshot().templates.loaded().is_some()
    });
    let dialog =
        crate::dialogs::send_to_agent(&screen.ctx, &screen.window, "item-do-4710").unwrap();
    card(&dialog, "review-pull-request");
    button(&dialog, "sy-start").emit_clicked();
    screen.until("the agent to be asked for", |s| {
        !s.sent("sessions.create").is_empty()
    });
    let sent = &screen.sent("sessions.create")[0];
    let prompt = sent["first_prompt"].as_str().unwrap();
    assert!(prompt.starts_with("Fix DO-4710: "), "{prompt}");
    assert_eq!(sent["workspace"]["branch"], "fix/DO-4710");
    screen.close();
}

/// A ticket need not belong to a repository: "Work in" has the three places of "New agent", only the
/// fields of the chosen one are shown, and the ticket is linked to the agent in each.
fn a_ticket_goes_to_a_folder_or_a_scratch_folder() {
    let screen = screen();
    let open =
        || crate::dialogs::send_to_agent(&screen.ctx, &screen.window, "item-do-4710").unwrap();
    let place = |d: &adw::Dialog| -> adw::ComboRow {
        named(d.upcast_ref(), "sy-send-place").downcast().unwrap()
    };
    let dialog = open();
    assert_eq!(place(&dialog).selected(), 0, "it starts with a worktree");
    assert!(row(&dialog, "sy-send-repo").is_visible());
    assert!(!row(&dialog, "sy-new-folder").is_visible());
    place(&dialog).set_selected(1);
    pump_until_idle();
    assert!(!row(&dialog, "sy-send-repo").is_visible());
    assert!(row(&dialog, "sy-new-folder").is_visible());
    // No folder yet: nothing is sent, and the repository it was given does not matter.
    button(&dialog, "sy-start").emit_clicked();
    pump_until_idle();
    assert!(screen.sent("sessions.create").is_empty());
    row(&dialog, "sy-new-folder").set_text("/srv/notes");
    button(&dialog, "sy-start").emit_clicked();
    screen.until("the agent to be asked for", |s| {
        s.sent("sessions.create").len() == 1
    });
    let sent = &screen.sent("sessions.create")[0];
    assert_eq!(sent["workspace"]["kind"], "folder");
    assert_eq!(sent["workspace"]["path"], "/srv/notes");
    assert_eq!(sent["source_item_id"], "item-do-4710");
    // A start that went through closes its dialog itself.
    pump_until_idle();

    // A scratch folder needs nothing, not even a repository.
    let dialog = open();
    row(&dialog, "sy-send-repo").set_text("");
    place(&dialog).set_selected(2);
    pump_until_idle();
    assert!(!row(&dialog, "sy-send-repo").is_visible());
    assert!(!row(&dialog, "sy-new-folder").is_visible());
    button(&dialog, "sy-start").emit_clicked();
    screen.until("the second agent", |s| s.sent("sessions.create").len() == 2);
    let sent = &screen.sent("sessions.create")[1];
    assert_eq!(sent["workspace"]["kind"], "scratch");
    assert_eq!(sent["source_item_id"], "item-do-4710");
    // A start that went through closes its dialog itself.
    pump_until_idle();
    screen.close();
}

/// A key in a blank or a card picked while the start is on its way starts no second agent.
fn one_start_at_a_time() {
    for to_agent in [false, true] {
        let screen = Screen::new(Default::default(), |data| {
            data.tickets.create_delay = std::time::Duration::from_secs(2);
        });
        screen.until("the templates", |s| {
            s.controller.snapshot().templates.loaded().is_some()
        });
        let dialog = if to_agent {
            let d = crate::dialogs::send_to_agent(&screen.ctx, &screen.window, "item-do-4710");
            let d = d.unwrap();
            card(&d, "write-tests");
            d
        } else {
            let d = crate::dialogs::new_agent(&screen.ctx, &screen.window, "", Some("write-tests"));
            pump_until_idle();
            row(&d, "sy-new-repo").set_text("/home/sam/code/infra");
            d
        };
        row(&dialog, "sy-blank-what to test").set_text("the parser");
        let start = button(&dialog, "sy-start");
        start.emit_clicked();
        row(&dialog, "sy-blank-what to test").set_text("the parsers");
        assert!(!start.is_sensitive(), "to agent: {to_agent}");
        card(&dialog, "empty");
        assert!(!start.is_sensitive());
        start.emit_clicked();
        screen.until("the agent to be asked for", |s| {
            !s.sent("sessions.create").is_empty()
        });
        std::thread::sleep(std::time::Duration::from_millis(700));
        screen.settle();
        assert_eq!(
            screen.sent("sessions.create").len(),
            1,
            "to agent: {to_agent}"
        );
        screen.close();
    }
}

/// A template that names no repository leaves the suggestion for the ticket to arrive.
fn a_card_keeps_the_suggested_repository() {
    let screen = Screen::new(Default::default(), |data| {
        data.suggest_delay = std::time::Duration::from_millis(500);
        let answer = serde_json::json!({
            "primary": {"name": "billing", "path": "/home/sam/code/billing"},
            "confidence": "high",
            "reason": "The ticket names it.",
            "method": "link",
        });
        let answer = serde_json::from_value(answer).unwrap();
        data.suggest = app_core::testing::FakeSuggest::Answer(answer);
    });
    screen.until("the templates", |s| {
        s.controller.snapshot().templates.loaded().is_some()
    });
    let open =
        || crate::dialogs::send_to_agent(&screen.ctx, &screen.window, "item-do-4710").unwrap();
    let repo = |d: &adw::Dialog| {
        let row: adw::EntryRow = named(d.upcast_ref(), "sy-send-repo").downcast().unwrap();
        row.text().to_string()
    };
    let plain = open();
    let before = repo(&plain);
    screen.until("the suggestion", |s| {
        !s.sent("workspace.suggest").is_empty()
    });
    screen.settle();
    let suggested = repo(&plain);
    assert_ne!(suggested, before, "the fake suggests another one");
    plain.force_close();
    let picked = open();
    card(&picked, "write-tests");
    screen.until("the suggestion", |s| s.sent("workspace.suggest").len() == 2);
    screen.settle();
    assert_eq!(repo(&picked), suggested);
    picked.force_close();
    screen.close();
}

/// Typing changes only the row it is about, and moving keeps the keyboard in the list.
fn the_list_is_not_made_anew_at_every_key() {
    let screen = screen();
    let (page, window) = settings(&screen);
    let find = |id: &str| named(page.root.upcast_ref(), id);
    let first = find("review-pull-request");
    let other = find("find-bug");
    row(&page.root, "sy-template-name").set_text("Re");
    row(&page.root, "sy-template-name").set_text("Rev");
    assert!(find("review-pull-request") == first, "the same row");
    assert!(find("find-bug") == other);
    button(&page.root, "sy-template-revert").emit_clicked();

    other.grab_focus();
    page.move_to("find-bug", 0);
    redraw(&screen, &page, "the new order", || {
        screen.ctx.templates.borrow().list()[0].id == "find-bug"
    });
    let focus = gtk::prelude::GtkWindowExt::focus(&window);
    assert!(focus.is_some_and(|f| f.ancestor(gtk::ListBox::static_type()).is_some()));
    window.destroy();
    screen.close();
}

fn a_list_that_could_not_be_read_says_why() {
    let screen = Screen::new(Default::default(), |data| {
        data.tickets.list_failure = Some("the database is locked".into());
    });
    screen.until("the failure", |s| {
        s.controller.snapshot().templates != app_core::state::Remote::NotAsked
    });
    let (page, window) = settings(&screen);
    let status = all(page.root.upcast_ref(), &|w| {
        w.downcast_ref::<adw::StatusPage>()
            .is_some_and(|s| s.title() == "No templates")
    });
    let said = status[0].clone().downcast::<adw::StatusPage>().unwrap();
    let said = said.description().unwrap_or_default();
    assert!(said.contains("database is locked"), "{said}");
    window.destroy();
    screen.close();
}

fn a_huge_line_is_cut_in_the_preview() {
    let label = crate::template_editor::message_label();
    let line = "x".repeat(2_000_000);
    crate::template_editor::show_message(&label, &[app_core::templates::Part::Filled(line)]);
    assert!(label.text().chars().count() < 5_000);
}

pub(crate) fn templates() {
    one_start_at_a_time();
    a_card_keeps_the_suggested_repository();
    the_list_is_not_made_anew_at_every_key();
    a_list_that_could_not_be_read_says_why();
    a_huge_line_is_cut_in_the_preview();
    a_ticket_fills_its_blanks_and_names_the_branch();
    a_ticket_goes_to_a_folder_or_a_scratch_folder();
    a_blank_is_asked_for_and_what_is_typed_survives_other_cards();
    a_folder_is_asked_for_and_a_missing_computer_is_kept();
    settings_save_once_and_keep_what_is_not_saved();
    lists_that_arrive_later_change_no_field();
    braces_and_angle_brackets_are_shown_as_text();
}
