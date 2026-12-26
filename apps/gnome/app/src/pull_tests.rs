//! The "Pull request" panel of the agent page and its notifications, in a real window with a real
//! terminal against the fake Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::notify::{Posted, Sink};
use crate::panel_tests::{all, named, running_terminal, Page};
use crate::pull_notices::PullNotices;
use crate::runterm::tests::{pump_until, pump_until_idle};
use adw::prelude::*;
use app_core::panel::Panel;
use app_core::pulls::{ASKS_SOMETHING, LOST_ANSWER, TEXT_IN_INPUT};
use app_core::state::Notice;
use app_core::testing::{sample_pull, FakeData, FakePulls};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use switchyard_proto::*;
use vte::prelude::*;

fn page(failing: bool, edit: impl FnOnce(&mut FakeData)) -> Page {
    let page = Page::new(1200, |data| {
        let s = &mut data.sessions[0];
        s.state = SessionState::Running;
        s.waiting_reason = None;
        s.question = None;
        s.pr_url = Some("https://github.com/acme/shop-api/pull/415".into());
        data.pulls = Some(FakePulls::sample(&data.sessions[0].id, failing));
        edit(data);
    });
    page.view
        .pull_pane()
        .set_interval(Duration::from_millis(100));
    page
}

/// The page follows Core, as the window makes it follow.
fn until(page: &Page, what: &str, mut done: impl FnMut() -> bool) {
    pump_until(what, || {
        page.view.refresh(&page.controller.snapshot());
        done()
    });
    pump_until_idle();
    page.view.refresh(&page.controller.snapshot());
    pump_until_idle();
}

fn texts(page: &Page) -> Vec<String> {
    all(&page.root(), &|w| w.is_mapped())
        .into_iter()
        .filter_map(|w| {
            if let Some(label) = w.downcast_ref::<gtk::Label>() {
                Some(label.text().to_string())
            } else {
                w.downcast_ref::<gtk::TextView>().map(|view| {
                    let b = view.buffer();
                    b.text(&b.start_iter(), &b.end_iter(), false).to_string()
                })
            }
        })
        .collect()
}

fn says(page: &Page, text: &str) -> bool {
    texts(page).iter().any(|t| t.contains(text))
}

fn there(page: &Page, name: &str) -> bool {
    all(&page.root(), &|w| w.widget_name() == name && w.is_mapped()).len() == 1
}

fn asked(page: &Page, method: &str) -> usize {
    page._core
        .methods_called()
        .iter()
        .filter(|m| *m == method)
        .count()
}

fn open(page: &Page) {
    page.click("sy-panel-pull");
    until(page, "the pull request", || {
        says(page, "Send large files in parts")
    });
}

fn pump_for(page: &Page, long: Duration) {
    let end = Instant::now() + long;
    while Instant::now() < end {
        page.view.refresh(&page.controller.snapshot());
        pump_until_idle();
    }
}

fn set_session(page: &Page, change: impl FnOnce(&mut Session)) {
    let session = {
        let mut data = page._core.data();
        change(&mut data.sessions[0]);
        data.sessions[0].clone()
    };
    page._core
        .push_event(&Event::SessionChanged(session.clone()));
    pump_until("the app to hear of the agent", || {
        page.controller.agent(&session.id).as_ref() == Some(&session)
    });
}

fn it_is_asked_only_while_shown() {
    let page = page(true, |_| {});
    let strip = || named(&page.root(), "sy-panel-pull");
    until(&page, "the strip", || strip().is_visible());
    assert_eq!(
        asked(&page, method::PULLS_GET),
        0,
        "nothing is asked for a closed panel"
    );
    open(&page);
    assert!(says(&page, "acme/shop-api #415 · open") && says(&page, "Blocked"));
    assert!(says(&page, "failed after 41 s") && says(&page, "Comments not resolved"));
    pump_until("Core to be asked again", || {
        asked(&page, method::PULLS_GET) >= 3
    });
    until(&page, "the mark", || strip().has_css_class("sy-needs-you"));
    page.click("sy-panel-pull");
    pump_for(&page, Duration::from_millis(400));
    let closed = asked(&page, method::PULLS_GET);
    pump_for(&page, Duration::from_millis(500));
    assert_eq!(asked(&page, method::PULLS_GET), closed);

    // A get that failed says so, and the next good one takes it back.
    open(&page);
    page._core.data().pulls.as_mut().unwrap().failure =
        Some((-32603, "GitHub did not answer".into()));
    until(&page, "the failure", || {
        says(&page, "GitHub did not answer")
    });
    until(&page, "it to go", || !says(&page, "GitHub did not answer"));
    page.close();

    let old = self::page(true, |data| data.pulls = None);
    pump_for(&old, Duration::from_millis(200));
    assert!(
        !named(&old.root(), "sy-panel-pull").is_visible(),
        "an older Core"
    );
    old.close();
}

fn a_log_opens_and_a_message_is_typed_only_into_an_empty_line() {
    let page = page(true, |_| {});
    let terminal = running_terminal(&page);
    let screen = || {
        terminal
            .text_format(vte::Format::Text)
            .map(|t| t.to_string())
            .unwrap_or_default()
    };
    until(&page, "the strip", || {
        named(&page.root(), "sy-panel-pull").is_visible()
    });
    open(&page);
    page.click("sy-pull-log-c1");
    until(&page, "the log", || says(&page, "unused variable: `total`"));
    assert!(says(&page, "Step: cargo clippy") && says(&page, "Only the part around the error."));

    // The owner has half a thought in the agent's input line.
    terminal.feed_child(b"half a thought");
    pump_until("it to be on the screen", || {
        screen().contains("half a thought")
    });
    page.click("sy-pull-send-all");
    until(&page, "why not", || says(&page, TEXT_IN_INPUT));
    assert_eq!(asked(&page, method::PULLS_SEND), 0);
    page.click("sy-pull-open-agent");
    assert!(!page.card().is_mapped(), "Open agent goes to the terminal");

    // Sent by the owner: the note goes, and the message is typed.
    terminal.feed_child(b"\r");
    pump_until_idle();
    open(&page);
    until(&page, "the note to go", || !says(&page, TEXT_IN_INPUT));
    named(&page.root(), "sy-pull-mark-c1")
        .downcast::<gtk::CheckButton>()
        .unwrap()
        .set_active(true);
    until(&page, "one marked", || {
        says_button(&page, "Send 1 to agent")
    });
    page.click("sy-pull-send-all");
    until(&page, "the message in the terminal", || {
        screen().contains("Check failed: Lint")
    });
    let sent = page._core.last_params(method::PULLS_SEND).unwrap();
    assert_eq!(sent["checks"], serde_json::json!(["c1"]));
    assert_eq!(sent["all"], false);
    // What the app typed is not the owner's.
    assert!(!page.terminals.input_has_text(&page.id));

    set_session(&page, |s| {
        s.state = SessionState::WaitingOnMe;
        s.waiting_reason = Some(WaitingReason::Terminal);
    });
    page.click("sy-pull-send-all");
    until(&page, "why not", || says(&page, ASKS_SOMETHING));
    assert_eq!(asked(&page, method::PULLS_SEND), 1);
    set_session(&page, |s| {
        s.state = SessionState::Running;
        s.waiting_reason = None;
    });
    until(&page, "the note to go with the question", || {
        !says(&page, ASKS_SOMETHING)
    });
    page.close();
}

fn the_keyboard_stays_on_the_pressed_button() {
    let page = page(true, |_| {});
    let _terminal = running_terminal(&page);
    open(&page);
    let send = named(&page.root(), "sy-pull-send-all");
    assert!(send.grab_focus());
    send.clone()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    let pane = page.view.pull_pane().clone();
    until(&page, "the message to be sent", || {
        asked(&page, method::PULLS_SEND) == 1 && !pane.is_busy()
    });
    assert_eq!(named(&page.root(), "sy-pull-send-all"), send, "not rebuilt");
    let focused = send.root().and_then(|root| root.focus());
    assert_eq!(
        focused.map(|w| w.widget_name().to_string()).as_deref(),
        Some("sy-pull-send-all")
    );
    page.close();
}

fn says_button(page: &Page, label: &str) -> bool {
    !all(&page.root(), &|w| {
        w.downcast_ref::<gtk::Button>()
            .is_some_and(|b| b.label().as_deref() == Some(label))
    })
    .is_empty()
}

fn merge_ready_follow_and_stop() {
    let page = page(false, |_| {});
    until(&page, "the strip", || {
        named(&page.root(), "sy-panel-pull").is_visible()
    });
    open(&page);
    let pane = page.view.pull_pane();
    page.click("sy-pull-merge");
    let dialog = pane.confirmation().expect("asked first");
    assert_eq!(
        dialog.heading().as_deref(),
        Some("Merge switchyard/shop-61-upload-parts into main?")
    );
    assert_eq!(asked(&page, method::PULLS_MERGE), 0);
    // It belongs to the agent it was opened for.
    let other = page
        .controller
        .snapshot()
        .agents
        .keys()
        .find(|id| **id != page.id)
        .cloned()
        .unwrap();
    page.view.select(&other, None, &page.controller.snapshot());
    pump_until_idle();
    assert!(pane.confirmation().is_none(), "gone with the agent");
    page.view
        .select(&page.id, None, &page.controller.snapshot());
    pump_until_idle();
    open(&page);
    page.click("sy-pull-merge");
    let dialog = pane.confirmation().expect("asked");
    dialog.emit_by_name::<()>("response", &[&"confirm"]);
    // A click closes it too; an emitted response does not.
    dialog.force_close();
    until(&page, "merged", || says(&page, "Merged"));
    let sent = page._core.last_params(method::PULLS_MERGE).unwrap();
    assert_eq!(
        (sent["head_sha"].as_str(), sent["method"].as_str()),
        (Some("4f2a9c1"), Some("squash"))
    );
    assert!(there(&page, "sy-pull-finish"), "Finish agent is offered");

    // A draft, and an answer that never comes.
    let mut draft = sample_pull(&page.id, false);
    let pull = draft.pull.as_mut().unwrap();
    pull.state = PullState::Draft;
    pull.merge_state = None;
    pull.url.push('6');
    page._core
        .data()
        .pulls
        .as_mut()
        .unwrap()
        .views
        .insert(page.id.clone(), draft);
    until(&page, "the draft", || there(&page, "sy-pull-ready"));
    page._core.data().silent.push(method::PULLS_READY.into());
    page.controller
        .set_write_timeout(Duration::from_millis(200));
    page.click("sy-pull-ready");
    until(&page, "the lost answer", || says(&page, LOST_ANSWER));
    // Core marks ready only the pull request that was shown.
    let sent = page._core.last_params(method::PULLS_READY).unwrap();
    let shown = page
        .controller
        .pull_view(&page.id)
        .unwrap()
        .pull
        .unwrap()
        .url;
    assert_eq!(sent["url"], shown.as_str());

    // Another address, and then none.
    page.click("sy-pull-follow");
    let address = named(&page.root(), "sy-pull-address")
        .downcast::<gtk::Entry>()
        .unwrap();
    address.set_text("https://example.com/nothing");
    page.click("sy-pull-follow-go");
    until(&page, "why not", || {
        says(&page, app_core::pulls::NOT_AN_ADDRESS)
    });
    address.set_text("  https://github.com/acme/shop-api/pull/7 ");
    page.click("sy-pull-follow-go");
    until(&page, "the other one", || {
        page.controller.snapshot().pulls[&page.id]
            .pull
            .as_ref()
            .is_some_and(|p| p.url.ends_with("/pull/7"))
    });
    page.click("sy-pull-stop");
    until(&page, "it to be forgotten", || {
        !named(&page.root(), "sy-panel-pull").is_visible() && !page.card().is_mapped()
    });
    assert!(page._core.last_params(method::PULLS_SET_URL).unwrap()["url"].is_null());
    // With none known, the Info panel takes an address.
    page.click("sy-panel-info");
    let field = named(&page.root(), "sy-info-pull")
        .downcast::<adw::EntryRow>()
        .unwrap();
    field.set_text("https://github.com/acme/shop-api/pull/9");
    field.emit_by_name::<()>("apply", &[]);
    until(&page, "its panel", || {
        named(&page.root(), "sy-panel-pull").is_visible()
            && says(&page, "Send large files in parts")
    });
    page.close();
}

fn a_thousand_of_each_draw_quickly() {
    let page = page(true, |data| {
        let id = data.sessions[0].id.clone();
        let view = data.pulls.as_mut().unwrap().views.get_mut(&id).unwrap();
        let pull = view.pull.as_mut().unwrap();
        let check = pull.checks[0].clone();
        let thread = ReviewThread {
            comments: pull.threads[0].comments.clone(),
            ..pull.threads[0].clone()
        };
        // And names without end, and one comment thread that is very long.
        pull.title = format!("Send large files in parts {}", "t".repeat(200_000));
        pull.threads[0].comments = vec![pull.threads[0].comments[0].clone(); 500];
        let many = pull.threads[0].clone();
        pull.checks = (0..1000)
            .map(|n| PullCheck {
                id: format!("c{n}"),
                name: format!("Check {n} {}", "n".repeat(if n < 3 { 200_000 } else { 0 })),
                text: "It **failed**".into(),
                ..check.clone()
            })
            .collect();
        pull.threads = (0..1000)
            .map(|n| ReviewThread {
                id: format!("t{n}"),
                line: Some(n),
                ..thread.clone()
            })
            .collect();
        pull.threads[0].comments = many.comments;
    });
    until(&page, "the strip", || {
        named(&page.root(), "sy-panel-pull").is_visible()
    });
    let started = Instant::now();
    open(&page);
    pump_until_idle();
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );
    let rows = all(&page.root(), &|w| {
        w.widget_name().starts_with("sy-pull-mark-")
    })
    .len();
    assert!(rows > 0 && rows < 400, "rows are made on demand: {rows}");
    let longest = texts(&page).iter().map(|t| t.len()).max().unwrap();
    assert!(longest < 2_000, "single lines are cut: {longest}");
    let comments = texts(&page)
        .iter()
        .filter(|t| t.starts_with("dana-levi"))
        .count();
    assert!(comments <= 40, "a long thread comes in parts: {comments}");
    page.close();
}

#[derive(Default)]
struct Desktop(RefCell<Vec<(String, Posted)>>);

impl Sink for Desktop {
    fn post(&self, id: &str, posted: &Posted) {
        self.0.borrow_mut().push((id.into(), posted.clone()));
    }
    fn withdraw(&self, id: &str) {
        self.0.borrow_mut().retain(|(at, _)| at != id);
    }
}

/// What comes later takes nothing away from what is being typed, and a pull request that waits is
/// marked before it was ever read here.
fn what_arrives_later_leaves_an_open_field_alone() {
    let page = page(true, |data| {
        data.sessions[0].pr_url = None;
        data.sessions[0].pull_needs_you = true;
        data.pulls = Some(FakePulls::default());
    });
    page.click("sy-panel-info");
    let field = || {
        named(&page.root(), "sy-info-pull")
            .downcast::<adw::EntryRow>()
            .unwrap()
    };
    field().set_text("https://github.com/acme/shop");
    set_session(&page, |s| s.usage.input_tokens += 1000);
    pump_for(&page, Duration::from_millis(100));
    assert_eq!(field().text(), "https://github.com/acme/shop");
    field().set_text("");
    set_session(&page, |s| {
        s.pr_url = Some("https://github.com/acme/shop-api/pull/415".into());
    });
    until(&page, "the mark from the agent", || {
        named(&page.root(), "sy-panel-pull").has_css_class("sy-needs-you")
    });
    assert_eq!(asked(&page, method::PULLS_GET), 0);
    // None is known yet: the address field is open, and stays with what is in it.
    page.click("sy-panel-pull");
    until(&page, "the field", || {
        says(&page, "No pull request is known")
    });
    let address = named(&page.root(), "sy-pull-address")
        .downcast::<gtk::Entry>()
        .unwrap();
    address.set_text("https://github.com/acme/");
    // Core holds what it says: a poll must not take it back.
    page._core.data().pulls = Some(FakePulls::sample(&page.id, true));
    page._core
        .push_event(&Event::PullRequestChanged(Box::new(sample_pull(
            &page.id, true,
        ))));
    until(&page, "the pull request", || {
        says(&page, "Send large files in parts")
    });
    assert!(address.is_mapped() && address.text() == "https://github.com/acme/");
    page.close();
}

/// What belongs to one agent does not act on the next one: nothing is asked for the newly shown
/// agent while the panel of the one before slides away, and a late answer moves nobody.
fn another_agent_gets_nothing_of_the_one_before() {
    let page = page(true, |data| {
        let s = &mut data.sessions[1];
        s.pr_url = Some("https://github.com/acme/shop-api/pull/7".into());
        let other = s.id.clone();
        let views = &mut data.pulls.as_mut().unwrap().views;
        views.insert(other.clone(), sample_pull(&other, true));
    });
    let other = page._core.data().sessions[1].id.clone();
    let select = |id: &str| {
        page.view.select(id, None, &page.controller.snapshot());
        pump_until_idle();
    };
    open(&page);
    named(&page.root(), "sy-pull-follow")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    let settings = gtk::Settings::default().unwrap();
    settings.set_gtk_enable_animations(true);
    select(&other);
    pump_for(&page, Duration::from_millis(500));
    settings.set_gtk_enable_animations(false);
    let asked_for = page._core.last_params(method::PULLS_GET).unwrap()["id"].clone();
    assert_eq!(asked_for, page.id.as_str());
    page.click("sy-panel-pull");
    until(&page, "the other panel", || page.card().is_mapped());
    assert!(
        !there(&page, "sy-pull-address"),
        "the field was opened for the other one"
    );
    page.close();

    // The address is pasted, and the owner goes elsewhere before Core answers.
    let page = self::page(false, |data| {
        data.sessions[0].pr_url = None;
        data.pulls = Some(FakePulls::default());
        data.method_delays
            .insert(method::PULLS_SET_URL.into(), Duration::from_millis(400));
    });
    let other = page._core.data().sessions[1].id.clone();
    page.click("sy-panel-info");
    let field = named(&page.root(), "sy-info-pull")
        .downcast::<adw::EntryRow>()
        .unwrap();
    field.set_text("https://github.com/acme/shop-api/pull/9");
    field.emit_by_name::<()>("apply", &[]);
    page.view.select(&other, None, &page.controller.snapshot());
    pump_until("the answer to be said", || {
        page.view.refresh(&page.controller.snapshot());
        page.said()
            .iter()
            .any(|t| t.starts_with("Following the pull request of "))
    });
    assert!(
        !page.card().is_mapped(),
        "no panel opened over another agent"
    );
    page.close();
}

/// An address that was typed and not followed is asked about before the app goes.
fn a_typed_address_is_asked_about_before_quitting() {
    let lost = |page: &Page| crate::leaving::unsaved(&page.ctx);
    let said = ["An address of a pull request you typed is not followed."];
    let page = page(true, |_| {});
    open(&page);
    assert!(lost(&page).is_empty());
    page.click("sy-pull-follow");
    let address = named(&page.root(), "sy-pull-address")
        .downcast::<gtk::Entry>()
        .unwrap();
    address.set_text("https://github.com/acme/");
    assert_eq!(lost(&page), said);
    // It went with the agent.
    let other = page._core.data().sessions[1].id.clone();
    page.view.select(&other, None, &page.controller.snapshot());
    pump_until_idle();
    assert!(lost(&page).is_empty());
    page.close();

    let page = self::page(false, |data| {
        data.sessions[0].pr_url = None;
        data.pulls = Some(FakePulls::default());
    });
    page.click("sy-panel-info");
    named(&page.root(), "sy-info-pull")
        .downcast::<adw::EntryRow>()
        .unwrap()
        .set_text("https://github.com/acme/");
    assert_eq!(lost(&page), said);
    // The rest of the panel goes on following the agent, and the field keeps what is in it.
    let field = named(&page.root(), "sy-info-pull");
    assert!(field.grab_focus());
    set_session(&page, |s| s.branch = Some("switchyard/renamed".into()));
    until(&page, "the new branch", || {
        says(&page, "switchyard/renamed")
    });
    let field = named(&page.root(), "sy-info-pull")
        .downcast::<adw::EntryRow>()
        .unwrap();
    assert_eq!(field.text(), "https://github.com/acme/");
    let focused = field.root().and_then(|root| root.focus());
    assert!(focused.is_some_and(|w| w.is_ancestor(&field)));
    assert_eq!(lost(&page), said);
    page.close();
}

/// An agent without an address has no pull request, whatever was read before.
fn without_an_address_there_is_none() {
    let page = page(true, |_| {});
    open(&page);
    set_session(&page, |s| s.pr_url = None);
    until(&page, "the icon to go", || {
        !named(&page.root(), "sy-panel-pull").is_visible()
    });
    page.close();
}

fn notifications_stay_until_opened_or_out_of_date() {
    let desktop = Desktop::default();
    let notices = PullNotices::default();
    let notice = |kind| Notice {
        kind,
        title: "shop: checks failed".into(),
        body: "Lint".into(),
        session_id: Some("a".into()),
        connector: None,
        question_id: None,
    };
    let mut state = app_core::state::AppState::default();
    state.loaded_once = true;
    let mut session = app_core::testing::sample_data().sessions.remove(0);
    session.id = "a".into();
    state.agents.insert("a".into(), session);
    assert!(!notices.show(&notice(NoticeKind::AgentFinished), &desktop));
    assert!(notices.show(&notice(NoticeKind::PullRequestChecks), &desktop));
    let posted = desktop.0.borrow()[0].1.clone();
    assert_eq!(posted.default.unwrap().0, "open-pull");
    // Nothing read about it yet, or only what was read before the failure: it stays.
    notices.sync(&state, &desktop);
    state.take_pull(sample_pull("a", false));
    notices.sync(&state, &desktop);
    assert_eq!(desktop.0.borrow().len(), 1);
    state.take_pull(sample_pull("a", true));
    notices.sync(&state, &desktop);
    assert_eq!(desktop.0.borrow().len(), 1);
    state.take_pull(sample_pull("a", false));
    notices.sync(&state, &desktop);
    assert!(desktop.0.borrow().is_empty(), "the checks pass now");

    notices.show(&notice(NoticeKind::PullRequestReview), &desktop);
    notices.opened("a", &desktop);
    assert!(desktop.0.borrow().is_empty());
    notices.show(&notice(NoticeKind::PullRequestMerged), &desktop);
    notices.withdraw_all(&desktop);
    assert!(desktop.0.borrow().is_empty(), "at quit");
}

pub(crate) fn the_pull_request_panel() {
    assert_eq!(Panel::PullRequest.title(), "Pull request");
    notifications_stay_until_opened_or_out_of_date();
    it_is_asked_only_while_shown();
    what_arrives_later_leaves_an_open_field_alone();
    another_agent_gets_nothing_of_the_one_before();
    without_an_address_there_is_none();
    a_typed_address_is_asked_about_before_quitting();
    a_log_opens_and_a_message_is_typed_only_into_an_empty_line();
    merge_ready_follow_and_stop();
    the_keyboard_stays_on_the_pressed_button();
    a_thousand_of_each_draw_quickly();
}
