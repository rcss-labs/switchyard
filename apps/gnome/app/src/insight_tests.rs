//! The screens of the six instruments on agents against the fake Core. Called from the one test
//! that owns GTK (`runterm::tests`).

use crate::panel_tests::{all, named, running_terminal, Page};
use crate::runterm::tests::{pump_until, pump_until_idle};
use adw::prelude::*;
use app_core::panel::Panel;
use app_core::testing::enable_insight;
use switchyard_proto::{Event, SessionState, SourceItem, SourceKind};
use vte::prelude::*;

pub fn the_instruments_on_agents() {
    an_older_core_shows_nothing_of_it();
    the_files_panel();
    a_low_window_still_shows_four_agents();
    the_environment_panel_and_the_marks();
    a_dropped_archive_becomes_a_bundle();
    what_was_left_running();
    the_branches_page();
    a_ticket_gives_its_bundle();
    a_new_agent_gets_the_bundles();
    several_starts_show_the_account_and_take_bundles();
    everything_fits_a_narrow_window();
}

fn with_it(width: i32) -> Page {
    Page::new(width, enable_insight)
}

/// The words of every label on screen under `root`.
fn words(root: &gtk::Widget) -> String {
    all(root, &|w| w.is::<gtk::Label>() && w.is_mapped())
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Label>().ok())
        .map(|l| l.text().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn until(page: &Page, what: &str, mut done: impl FnMut(&gtk::Widget) -> bool) {
    let root = page.root();
    pump_until(what, || {
        page.view.refresh(&page.controller.snapshot());
        done(&root)
    });
}

fn open(page: &Page, panel: Panel) {
    page.view
        .select(&page.id, Some(panel), &page.controller.snapshot());
    pump_until_idle();
}

fn calls(page: &Page, method: &str) -> usize {
    let methods = page._core.methods_called();
    methods.iter().filter(|m| *m == method).count()
}

fn click(root: &gtk::Widget, name: &str) {
    named(root, name)
        .downcast::<gtk::Button>()
        .expect("a button")
        .emit_clicked();
    pump_until_idle();
}

fn narrow(what: &str, widget: &impl IsA<gtk::Widget>) {
    let (min, ..) = widget.measure(gtk::Orientation::Horizontal, -1);
    if min > 360 {
        for w in all(widget.upcast_ref(), &|w| {
            w.is_visible() && w.measure(gtk::Orientation::Horizontal, -1).0 > 360
        }) {
            eprintln!(
                "{} {} {}",
                w.type_(),
                w.widget_name(),
                w.measure(gtk::Orientation::Horizontal, -1).0
            );
        }
    }
    assert!(min <= 360, "{what} needs {min} pixels");
}

fn an_older_core_shows_nothing_of_it() {
    let page = Page::new(1000, |_| {});
    for panel in ["files", "environment", "bundles"] {
        let button = named(&page.root(), &format!("sy-panel-{panel}"));
        assert!(!button.is_visible(), "{panel}");
    }
    assert!(!named(&page.root(), "sy-account-marks").is_visible());
    page.close();
}

fn the_files_panel() {
    // The sample cannot tell which files were never opened; here it can.
    let page = Page::new(1000, |data| {
        enable_insight(data);
        for files in data.insight.files.values_mut() {
            files.never_known = true;
        }
    });
    until(&page, "the icon", |root| {
        named(root, "sy-panel-files").is_visible()
    });
    assert_eq!(calls(&page, "sessions.files"), 0, "nothing shows them");
    open(&page, Panel::Files);
    until(&page, "the files", |root| {
        words(root).contains("src/pay.rs")
    });
    let said = words(&page.root());
    for wanted in [
        "Reads through shell commands are not seen.",
        "in part",
        "Explore",
    ] {
        assert!(said.contains(wanted), "{wanted}: {said}");
    }
    let never = named(&page.root(), "sy-files-list-4")
        .downcast::<gtk::ToggleButton>()
        .unwrap();
    never.set_active(true);
    until(&page, "the files it never opened", |root| {
        words(root).contains("src/refund.rs")
    });
    click(&page.root(), "sy-file-tell");
    until(&page, "the sentence in the field", |root| {
        all(root, &|w| {
            w.widget_name() == "sy-tell-text" && w.is_mapped()
        })
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::TextView>().ok())
        .any(|view| crate::util::text_of(&view) == "Read src/refund.rs before you go on.")
    });
    assert_eq!(calls(&page, "sessions.tell"), 0, "the owner sends it");
    // A change of the agent with nothing new in it asks for nothing.
    let asked = calls(&page, "sessions.files");
    let agent = page._core.data().sessions[0].clone();
    page._core.push_event(&Event::SessionChanged(agent));
    pump_until_idle();
    until(&page, "the change", |_| true);
    pump_until_idle();
    assert_eq!(calls(&page, "sessions.files"), asked);
    let search = named(&page.root(), "sy-files-search")
        .downcast::<gtk::SearchEntry>()
        .unwrap();
    search.set_text("refund");
    pump_until("the search to be asked", || {
        let sent = page._core.last_params("sessions.files");
        sent.is_some_and(|p| p["query"] == "refund")
    });
    narrow("the files", &named(&page.root(), "sy-files"));
    page.view
        .select(&page.id, None, &page.controller.snapshot());
    pump_until("the panel to close", || !search.is_mapped());
    assert_eq!(search.text(), "", "closing clears the search");
    open(&page, Panel::Files);
    pump_until("to be asked without it", || {
        let sent = page._core.last_params("sessions.files");
        sent.is_some_and(|p| p.get("query").is_none())
    });
    page.close();
}

fn the_environment_panel_and_the_marks() {
    // Nothing is known yet: the line has its height all the same.
    let bare = Page::new(360, |data| {
        enable_insight(data);
        data.sessions[0].account = None;
    });
    let line = named(&bare.root(), "sy-account-marks");
    assert!(line.is_visible());
    let empty = line.height();
    assert!(empty > 0 && words(&line).contains("Account not known"));
    let mut agent = bare._core.data().sessions[0].clone();
    agent.account = bare._core.data().insight.account.values().next().cloned();
    let github = agent.account.as_mut().unwrap().github.as_mut().unwrap();
    github.login = "a-very-long-login-".repeat(8);
    bare._core.push_event(&Event::SessionChanged(agent));
    until(&bare, "the account", |root| {
        words(root).contains("AWS production")
    });
    let line = named(&bare.root(), "sy-account-marks");
    assert_eq!(line.height(), empty, "the terminal below keeps its size");
    assert!(line
        .tooltip_text()
        .unwrap()
        .contains(&"a-very-long-login-".repeat(8)));
    narrow("a long account", &line);
    bare.close();
    let page = Page::new(1000, |data| {
        enable_insight(data);
        let wait = std::time::Duration::from_millis(1500);
        data.method_delays.insert("sessions.account".into(), wait);
    });
    until(&page, "the marks", |root| {
        let marks = named(root, "sy-account-marks");
        marks.is_visible() && words(root).contains("AWS production")
    });
    click(&page.root(), "sy-account-marks");
    until(&page, "the environment", |root| {
        words(root).contains("the agent does not find it")
    });
    let said = words(&page.root());
    for wanted in [
        "123456789012 (production)",
        "ops-readonly",
        "A command may choose another profile",
        "AWS_PROFILE",
        "differs from your terminal",
        "only in your terminal",
    ] {
        assert!(said.contains(wanted), "{wanted}: {said}");
    }
    assert_eq!(
        said.matches("This is what the agent starts with").count(),
        1
    );
    click(&page.root(), "sy-look-again");
    until(&page, "the button off while AWS is asked", |root| {
        let again = named(root, "sy-look-again");
        !again.is_sensitive() && words(&again).contains("Asking AWS")
    });
    pump_until("to be asked again, AWS too", || {
        let sent = page._core.last_params("sessions.account");
        sent.is_some_and(|p| p["ask_aws"] == true)
    });
    click(&page.root(), "sy-use-path");
    pump_until("the PATH", || calls(&page, "agents.refresh_path") == 1);
    pump_until("it to be said", || {
        page.said().iter().any(|s| s.contains("is used from now"))
    });
    // A name with nothing to put it on is said at Save.
    let marks = crate::account_marks::MarksEditor::new(&[]);
    assert!(!marks.incomplete());
    let half = switchyard_proto::AccountMark {
        kind: switchyard_proto::MarkKind::AwsAccount,
        value: String::new(),
        name: "production".into(),
        colour: switchyard_proto::ProjectColor::Pink,
    };
    assert!(crate::account_marks::MarksEditor::new(&[half]).incomplete());
    narrow("the environment", &named(&page.root(), "sy-environment"));
    page.close();
}

fn a_dropped_archive_becomes_a_bundle() {
    // Nothing is pasted into a question; this agent is at work.
    let page = Page::new(1000, |data| {
        enable_insight(data);
        data.sessions[0].state = SessionState::Running;
        data.sessions[0].waiting_reason = None;
        data.sessions[0].question = None;
    });
    let terminal = running_terminal(&page);
    until(&page, "the icon", |root| {
        named(root, "sy-panel-bundles").is_visible()
    });
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("node-3.tar.gz");
    std::fs::write(&archive, b"x").unwrap();
    crate::attach_ui::give(
        &page.ctx,
        &page.terminals,
        &page.id,
        crate::attach_ui::Given::Files(vec![archive]),
    );
    pump_until("the bundle to be added", || {
        calls(&page, "bundles.add") == 1
    });
    assert_eq!(calls(&page, "sessions.attach"), 0);
    open(&page, Panel::Bundles);
    until(&page, "the cards", |root| {
        let said = words(root);
        said.contains("node-3.tar.gz") && said.contains("would leave the folder")
    });
    narrow("the bundles", &named(&page.root(), "sy-bundles"));
    assert!(named(&named(&page.root(), "sy-bundle-b1"), "sy-bundle-copy").is_visible());
    // A card that moves on keeps its button, and the keyboard with it.
    let cancel = named(&named(&page.root(), "sy-bundle-b2"), "sy-bundle-drop");
    assert!(cancel.grab_focus());
    let mut moved = page._core.data().insight.bundles.values().next().unwrap()[1].clone();
    moved.done = Some(777);
    page._core.push_event(&Event::BundleChanged {
        session_id: page.id.clone(),
        bundle: Box::new(moved),
    });
    until(&page, "the progress", |root| words(root).contains("777"));
    assert_eq!(
        named(&named(&page.root(), "sy-bundle-b2"), "sy-bundle-drop"),
        cancel
    );
    assert!(cancel.has_focus() || cancel.is_focus());
    crate::bundle_tell::tell(&page.ctx, &page.terminals, &page.id, "node-3");
    pump_until("the agent to be told", || {
        let screen = terminal.text_format(vte::Format::Text).unwrap_or_default();
        screen.replace('\n', "").contains("A log bundle is in")
    });
    // The card offers it too, for an agent that was not told.
    let sent = page.ctx.commanded.borrow().len();
    click(&named(&page.root(), "sy-bundle-b1"), "sy-bundle-tell");
    assert!(page.ctx.commanded.borrow()[sent..]
        .iter()
        .any(|c| c.starts_with("TellBundle") && c.contains("\"b1\"")));
    let first = all(&page.root(), &|w| w.widget_name() == "sy-bundle-drop").len();
    click(&page.root(), "sy-bundle-drop");
    until(&page, "a card to go", |root| {
        all(root, &|w| w.widget_name() == "sy-bundle-drop").len() == first - 1
    });
    // With a half typed line in the terminal nothing is typed, and the bundle stays offered.
    terminal.feed_child(b"half a thought");
    pump_until("the line", || page.terminals.input_has_text(&page.id));
    let told = calls(&page, "bundles.told");
    let said = page.said().len();
    click(&named(&page.root(), "sy-bundle-b3"), "sy-bundle-tell");
    crate::bundle_tell::tell(&page.ctx, &page.terminals, &page.id, "b3");
    pump_until("it to be said", || {
        page.said()[said..]
            .iter()
            .any(|s| s == "There is a line in its terminal. Nothing was sent.")
    });
    assert_eq!(calls(&page, "bundles.told"), told);
    assert!(named(&named(&page.root(), "sy-bundle-b3"), "sy-bundle-tell").is_visible());
    page._core.stop_accepting();
    page._core.kick_clients();
    pump_until("no connection", || {
        !page.controller.snapshot().is_connected()
    });
    let second = dir.path().join("node-4.tar.gz");
    std::fs::write(&second, b"x").unwrap();
    let given = crate::attach_ui::Given::Files(vec![second]);
    crate::attach_ui::give(&page.ctx, &page.terminals, &page.id, given);
    assert!(page.said().iter().any(|s| s.contains("Drop it again")));
    page.close();
}

fn alone(page: &Page, child: &impl IsA<gtk::Widget>, width: i32) -> gtk::Window {
    let window = gtk::Window::new();
    window.set_default_size(width, 700);
    window.set_child(Some(child));
    window.present();
    pump_until_idle();
    let _ = page;
    window
}

fn what_was_left_running() {
    let page = with_it(1000);
    let card = crate::running_card::RunningCard::new(page.ctx.clone());
    let window = alone(&page, &card.root, 360);
    card.refresh(&page.controller.snapshot());
    pump_until("what runs", || {
        card.refresh(&page.controller.snapshot());
        words(card.root.upcast_ref()).contains("npm > node")
    });
    narrow("left running", &card.root);
    // Among other things of its page it comes first while it has rows.
    let around = gtk::Box::new(gtk::Orientation::Vertical, 0);
    window.set_child(None::<&gtk::Widget>);
    around.append(&gtk::Label::new(Some("graphs")));
    around.append(&card.root);
    window.set_child(Some(&around));
    pump_until_idle();
    card.refresh(&page.controller.snapshot());
    assert_eq!(around.first_child().as_ref(), Some(card.root.upcast_ref()));
    let root: gtk::Widget = card.root.clone().upcast();
    let stops = || all(&root, &|w| w.widget_name() == "sy-running-stop");
    let rows = stops().len();
    // The second row is not touched by what happens to the first.
    let other = stops()[1].clone();
    click(&root, "sy-running-stop");
    pump_until("force to be offered", || {
        card.refresh(&page.controller.snapshot());
        words(&root).contains("5173")
            && stops()[0]
                .downcast_ref::<gtk::Button>()
                .is_some_and(|b| b.label().as_deref() == Some("Stop by force"))
    });
    assert_eq!(stops()[1], other, "kept by id");
    // Under the pointer a stopped row stays where it is, so that nothing moves up to it.
    card.hold(true);
    click(&root, "sy-running-stop");
    pump_until("it to stop", || {
        card.refresh(&page.controller.snapshot());
        words(&root).contains("No longer running.")
    });
    assert_eq!(stops().len(), rows);
    assert!(!stops()[0].is_sensitive());
    assert_eq!(stops()[1], other);
    card.hold(false);
    pump_until("it to go", || {
        card.refresh(&page.controller.snapshot());
        stops().len() == rows - 1
    });
    around.remove(&card.root);
    pump_until_idle();
    assert!(page.controller.snapshot().insight.running.shown().is_none());
    window.destroy();
    page.close();
}

fn the_branches_page() {
    let page = with_it(1000);
    let branches = crate::branches_page::BranchesPage::new(page.ctx.clone());
    assert_eq!(calls(&page, "branches.list"), 0);
    let window = alone(&page, &branches.root, 360);
    let root: gtk::Widget = branches.root.clone().upcast();
    pump_until("the branches", || {
        branches.refresh(&page.controller.snapshot());
        words(&root).contains("4 ahead, 12 behind main")
    });
    assert!(words(&root).contains("not pushed at all"));
    narrow("the branches", &branches.root);
    // Narrow: two lines a row. Wide: one, with the same places in every row.
    // Where each stands in its card: (left, middle).
    let at = |root: &gtk::Widget, name: &str| {
        all(root, &|w| w.widget_name() == name && w.is_mapped())
            .iter()
            .filter_map(|w| {
                let mut card = w.parent()?;
                while !card.has_css_class("card") {
                    card = card.parent()?;
                }
                w.compute_bounds(&card)
            })
            .map(|b| (b.x() as i32, (b.y() + b.height() / 2.0) as i32))
            .collect::<Vec<_>>()
    };
    let two_lines = |root: &gtk::Widget| {
        let (agent, base) = (at(root, "sy-branch-open"), at(root, "sy-branch-base"));
        !base.is_empty() && base.iter().zip(&agent).all(|(b, a)| b.1 > a.1 + 10)
    };
    pump_until("two lines", || two_lines(&root));
    window.destroy();
    let wide = crate::branches_page::BranchesPage::new(page.ctx.clone());
    let wide_window = alone(&page, &wide.root, 1200);
    let wide_root: gtk::Widget = wide.root.clone().upcast();
    pump_until("one line with fixed places", || {
        wide.refresh(&page.controller.snapshot());
        let (agents, bases) = (
            at(&wide_root, "sy-branch-open"),
            at(&wide_root, "sy-branch-base"),
        );
        bases.len() > 1
            && bases
                .iter()
                .zip(&agents)
                .all(|(b, a)| b.0 == bases[0].0 && (b.1 - a.1).abs() < 8)
    });
    wide_window.destroy();
    let branches = crate::branches_page::BranchesPage::new(page.ctx.clone());
    let window = alone(&page, &branches.root, 360);
    let root: gtk::Widget = branches.root.clone().upcast();
    pump_until("them again", || {
        branches.refresh(&page.controller.snapshot());
        words(&root).contains("4 ahead")
    });
    pump_until_idle();
    branches.refresh(&page.controller.snapshot());
    let kept = named(&root, &format!("sy-branch-{}", page.id));
    click(&root, "sy-fetch");
    pump_until("the fetch", || {
        branches.refresh(&page.controller.snapshot());
        calls(&page, "branches.fetch") == 1
    });
    assert_eq!(named(&root, &format!("sy-branch-{}", page.id)), kept);
    click(&root, "sy-sort-Agent");
    window.destroy();
    page.close();
}

fn everything_fits_a_narrow_window() {
    let page = with_it(360);
    until(&page, "the marks", |root| {
        words(root).contains("AWS production")
    });
    narrow("the marks", &named(&page.root(), "sy-account-marks"));
    for (panel, name) in [
        (Panel::Files, "sy-files"),
        (Panel::Environment, "sy-environment"),
        (Panel::Bundles, "sy-bundles"),
    ] {
        open(&page, panel);
        until(&page, "the panel", |root| named(root, name).is_mapped());
        narrow(panel.title(), &named(&page.root(), name));
    }
    let settings = crate::settings::SettingsView::new(page.ctx.clone());
    let window = alone(&page, &settings.root, 360);
    settings.show_page(crate::ctx::SettingsPage::General);
    pump_until("the settings", || {
        settings.refresh(&page.controller.snapshot());
        !all(settings.root.upcast_ref(), &|w| {
            w.widget_name() == "sy-mark"
        })
        .is_empty()
    });
    narrow("the settings", &settings.root);
    window.destroy();
    page.close();
}

fn a_ticket_gives_its_bundle() {
    let page = with_it(1000);
    let view = crate::item_view::ItemView::new(page.ctx.clone());
    let state = page.controller.snapshot();
    let mut item = state.inbox[0].clone();
    item.source = SourceKind::Jira;
    item.detail = serde_json::from_value(serde_json::json!({
        "type_label": "Bug", "chips": [], "facts": [],
        "sections": [{"title": "Attachments", "collapsed": false, "links": [
            {"title": "support-bundle.zip", "attachment_id": "77"},
            {"title": "screen.png", "attachment_id": "78"}]}]
    }))
    .unwrap();
    view.show(&item, None, state.settings.as_ref());
    pump_until_idle();
    let buttons = all(view.root.upcast_ref(), &|w| {
        w.widget_name() == "sy-give-bundle"
    });
    assert_eq!(buttons.len(), 1, "for the archive alone");
    let button = buttons[0].clone().downcast::<gtk::MenuButton>().unwrap();
    let window = alone(&page, &view.root, 1000);
    button.popup();
    pump_until_idle();
    let popover = button.popover().unwrap();
    click(popover.upcast_ref(), &format!("sy-give-{}", page.id));
    pump_until("the attachment to be given", || {
        let sent = page._core.last_params("bundles.from_ticket");
        sent.is_some_and(|p| p["attachment_id"] == "77")
    });
    window.destroy();
    page.close();
}

fn a_new_agent_gets_the_bundles() {
    let page = Page::new(1000, |data| {
        enable_insight(data);
        app_core::testing::sample_later(data);
    });
    let files = crate::attach_ui::FilesPart::new(&page.ctx).expect("files");
    let dir = tempfile::tempdir().unwrap();
    let paths = ["node.tgz", "notes.txt"].map(|name| {
        let path = dir.path().join(name);
        std::fs::write(&path, b"x").unwrap();
        path
    });
    assert!(files.take(crate::attach_ui::Given::Files(paths.to_vec())));
    assert_eq!(files.take_paths(), [paths[1].to_string_lossy()]);
    // A folder is no bundle, whatever its name.
    let folder = dir.path().join("x.zip");
    std::fs::create_dir(&folder).unwrap();
    files.take(crate::attach_ui::Given::Files(vec![folder]));
    assert_eq!(files.bundle_paths(), [paths[0].to_string_lossy()]);
    assert_eq!(files.bundle_paths().len(), 1);
    page.close();
}

fn several_starts_show_the_account_and_take_bundles() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("node.tgz");
    std::fs::write(&archive, b"x").unwrap();
    let screen = crate::item_actions_tests::Screen::new(Default::default(), |data| {
        enable_insight(data);
        app_core::testing::sample_later(data);
        for item in &mut data.inbox {
            item.session_id = None;
        }
    });
    screen.until("the templates", |s| {
        s.controller.snapshot().templates.loaded().is_some()
    });
    let state = screen.controller.snapshot();
    let items: Vec<SourceItem> = ["item-do-4710", "item-gh-231"]
        .iter()
        .filter_map(|id| crate::tickets::shown_item(&state, id))
        .collect();
    screen.ctx.screen_files.borrow_mut().push(archive.clone());
    let sheet = crate::start_sheet::open(&screen.ctx, &screen.window, items, |_| {});
    let root: gtk::Widget = sheet.clone().upcast();
    pump_until("the account", || {
        words(&root).contains("will work as AWS production")
    });
    let start = named(&root, "sy-start-all")
        .downcast::<gtk::Button>()
        .unwrap();
    pump_until("the repositories", || start.is_sensitive());
    pump_until_idle();
    // Drawn again and again, asked once for each place.
    let asked = screen.sent("accounts.preview").len();
    for _ in 0..5 {
        pump_until_idle();
    }
    assert_eq!(screen.sent("accounts.preview").len(), asked);
    start.emit_clicked();
    pump_until("both agents", || screen.sent("sessions.create").len() == 2);
    for create in screen.sent("sessions.create") {
        assert_eq!(create["bundles"][0], archive.to_string_lossy().as_ref());
        assert!(create["attachments"]
            .as_array()
            .is_none_or(|a| a.is_empty()));
    }
    sheet.force_close();
    screen.close();
}

/// With "Branches" among the screens below the list.
fn a_low_window_still_shows_four_agents() {
    let page = with_it(1000);
    let sidebar = crate::sidebar::Sidebar::new(page.ctx.clone());
    let window = alone(&page, &sidebar.root, 270);
    window.set_default_size(270, 600);
    let root: gtk::Widget = sidebar.root.clone().upcast();
    // Rows are as high as the app draws them.
    crate::theme::install();
    pump_until("four agents", || {
        sidebar.refresh(&page.controller.snapshot());
        let rows = all(&root, &|w| w.widget_name().starts_with("agent:"));
        let shown = rows.iter().filter(|row| {
            let list = row.ancestor(gtk::ScrolledWindow::static_type()).unwrap();
            row.compute_bounds(&list).is_some_and(|b| {
                b.height() > 0.0 && b.y() + b.height() <= list.height() as f32 + 1.0
            })
        });
        shown.count() >= 4
    });
    // "2 servers" on an agent's row leads to where they are.
    let sent = page.ctx.commanded.borrow().len();
    click(&root, "sy-row-servers");
    assert_eq!(page.ctx.commanded.borrow()[sent..], ["OpenMachine"]);
    window.destroy();
    page.close();
}
