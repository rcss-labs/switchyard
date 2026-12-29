//! Circles, two agents on one file, and the limits, in a real window with a real terminal against the
//! fake Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::limits_view::LimitsCard;
use crate::panel_tests::{all, named, running_terminal, Page};
use crate::runterm::tests::{pump_until, pump_until_idle};
use adw::prelude::*;
use app_core::limits::{self, TypeRequest};
use app_core::pulls::TEXT_IN_INPUT;
use app_core::testing::{FakeData, FakeWatch};
use chrono::{Duration, Utc};
use switchyard_proto::*;
use vte::prelude::*;

fn page(edit: impl FnOnce(&mut FakeData)) -> Page {
    Page::new(1200, |data| {
        let first = data.sessions[0].id.clone();
        let second = data.sessions[1].id.clone();
        data.watch = Some(FakeWatch::sample(&first, &second));
        let s = &mut data.sessions[0];
        s.state = SessionState::Running;
        s.waiting_reason = None;
        s.question = None;
        edit(data);
    })
}

fn circles() -> Option<Circles> {
    Some(Circles {
        since: Utc::now() - Duration::minutes(23),
        kind: CircleKind::SameError,
        tries: 6,
        calls: None,
        sample: Some("test upload::retry ... FAILED".into()),
        command: Some("cargo test upload".into()),
        changed_after_try: Some(4),
    })
}

fn until(page: &Page, what: &str, mut done: impl FnMut() -> bool) {
    pump_until(what, || {
        page.view.refresh(&page.controller.snapshot());
        done()
    });
    pump_until_idle();
    page.view.refresh(&page.controller.snapshot());
    pump_until_idle();
}

fn says_in(root: &gtk::Widget, text: &str) -> bool {
    all(root, &|w| w.is_mapped()).into_iter().any(|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.text().contains(text))
    })
}

fn says(page: &Page, text: &str) -> bool {
    says_in(&page.root(), text)
}

fn shown(page: &Page, name: &str) -> usize {
    all(&page.root(), &|w| w.widget_name() == name && w.is_mapped()).len()
}

fn words(page: &Page) -> gtk::TextView {
    all(&page.root(), &|w| {
        w.widget_name() == "sy-tell-text" && w.is_mapped()
    })[0]
        .clone()
        .downcast()
        .unwrap()
}

fn text_of(view: &gtk::TextView) -> String {
    let buffer = view.buffer();
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), false)
        .to_string()
}

fn screen(terminal: &vte::Terminal) -> String {
    terminal
        .text_format(vte::Format::Text)
        .map(|t| t.to_string())
        .unwrap_or_default()
}

fn asked(page: &Page, method: &str) -> usize {
    page._core
        .methods_called()
        .iter()
        .filter(|m| *m == method)
        .count()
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
        page.controller.snapshot().agents.get(&session.id) == Some(&session)
    });
}

fn words_for_an_agent_in_circles() {
    let page = page(|data| data.sessions[0].circles = circles());
    let terminal = running_terminal(&page);
    until(&page, "the bar", || {
        says(&page, "This agent seems to go in circles for 23 min")
    });
    assert!(says(
        &page,
        "Nothing in the code changed since the fourth try."
    ));
    assert_eq!(shown(&page, "sy-tell-text"), 0);
    page.click("sy-circles-tell");
    assert!(
        page.focus_is_in(&words(&page)),
        "the field takes the keyboard"
    );
    words(&page)
        .buffer()
        .set_text("Port 8080 is taken: pick a free one.");
    // The sign ends while the words are half typed: they stay, with the keyboard, and are asked
    // about.
    set_session(&page, |s| s.circles = None);
    until(&page, "the sign to go", || {
        !says(&page, "seems to go in circles")
    });
    assert_eq!(
        text_of(&words(&page)),
        "Port 8080 is taken: pick a free one."
    );
    assert!(page.focus_is_in(&words(&page)), "not the terminal");
    // The cards above the terminal change their height.
    page._core.data().watch.as_mut().unwrap().collisions.clear();
    page._core.push_event(&Event::CollisionsChanged {});
    until(&page, "the card to go", || {
        !says(&page, "is changed by two agents")
    });
    assert!(page.focus_is_in(&words(&page)), "not the terminal");
    let kept = "Words for an agent are not sent.".to_string();
    assert!(crate::leaving::unsaved(&page.ctx).contains(&kept));
    assert_eq!(asked(&page, method::SESSIONS_TELL), 0);

    page.click("sy-tell-send");
    until(&page, "the words in the terminal", || {
        screen(&terminal).contains("pick a free one.")
    });
    until(&page, "to be told", || {
        page.said().iter().any(|t| t.starts_with("Sent to "))
    });
    assert_eq!(asked(&page, method::SESSIONS_TELL), 1);
    assert!(!crate::leaving::unsaved(&page.ctx).contains(&kept));
    until(&page, "the field to go", || {
        shown(&page, "sy-tell-text") == 0
    });

    // Words in the agent's input line are not joined.
    terminal.feed_child(b"half a thought");
    pump_until_idle();
    set_session(&page, |s| s.circles = circles());
    until(&page, "the bar again", || {
        shown(&page, "sy-circles-tell") == 1
    });
    page.click("sy-circles-tell");
    words(&page).buffer().set_text("Stop.");
    page.click("sy-tell-send");
    until(&page, "why not", || says(&page, TEXT_IN_INPUT));
    assert_eq!(asked(&page, method::SESSIONS_TELL), 1);
    assert_eq!(text_of(&words(&page)), "Stop.");

    // "It is fine" that did not get through says so.
    page._core.data().watch.as_mut().unwrap().refuse_quiet = true;
    page.click("sy-circles-fine");
    until(&page, "to be told of the failure", || {
        page.said().iter().any(|t| t.contains("no such card"))
    });
    page._core.data().watch.as_mut().unwrap().refuse_quiet = false;
    page.click("sy-circles-fine");
    until(&page, "to be quiet", || {
        shown(&page, "sy-circles-fine") == 0
    });
    assert_eq!(
        page._core
            .last_params(method::SESSIONS_CIRCLES_QUIET)
            .unwrap()["quiet"],
        true
    );
    page.close();
}

fn the_tries_of_one_agent() {
    let page = page(|data| data.sessions[0].circles = circles());
    until(&page, "the bar", || shown(&page, "sy-circles-tries") == 1);
    page.click("sy-circles-tries");
    until(&page, "the tries", || {
        page.view
            .watch()
            .tries_dialog()
            .is_some_and(|d| says_in(d.upcast_ref(), "cargo test upload"))
    });
    let dialog = page.view.watch().tries_dialog().unwrap();
    assert!(says_in(
        dialog.upcast_ref(),
        "Files changed before this try"
    ));
    let other = page._core.data().sessions[1].id.clone();
    page.view.select(&other, None, &page.controller.snapshot());
    pump_until_idle();
    assert!(
        page.view.watch().tries_dialog().is_none(),
        "of the agent before"
    );
    page.close();
}

fn two_agents_on_one_file() {
    let page = page(|_| {});
    until(&page, "the card", || {
        says(&page, "src/client.rs is changed by two agents")
    });
    assert!(says(
        &page,
        "They will collide when the second one is merged."
    ));
    assert!(says(&page, "Lines 40 to 62") && says(&page, "Pull request open"));
    assert!(!says(&page, "Cargo.lock"), "a generated file is no card");
    page.click("sy-collision-tell");
    until(&page, "the words", || shown(&page, "sy-tell-text") == 1);
    assert!(
        page.focus_is_in(&words(&page)),
        "the field takes the keyboard"
    );
    assert!(says(&page, "To Review retry logic"));
    let start = text_of(&words(&page));
    assert!(start.starts_with("Another agent, \""), "{start}");
    words(&page).buffer().set_text("Mine now.");
    assert_eq!(asked(&page, method::SESSIONS_TELL), 0, "nothing by itself");

    // Core changes who is second: the edited words stay for the one they were written to.
    let other = page._core.data().sessions[0].id.clone();
    page._core.data().watch.as_mut().unwrap().collisions[0].second = other.clone();
    page._core.push_event(&Event::CollisionsChanged {});
    until(&page, "the new second one", || {
        page.controller.snapshot().collisions[0].second == other
    });
    until(&page, "the kept words", || {
        shown(&page, "sy-tell-text") == 1
    });
    assert_eq!(text_of(&words(&page)), "Mine now.");
    assert!(says(&page, "To Review retry logic"));
    page.click("sy-collision-tell");
    until(&page, "a field for the new second one", || {
        shown(&page, "sy-tell-text") == 2
    });
    let texts: Vec<String> = all(&page.root(), &|w| {
        w.widget_name() == "sy-tell-text" && w.is_mapped()
    })
    .into_iter()
    .map(|w| text_of(&w.downcast().unwrap()))
    .collect();
    assert!(texts.iter().any(|t| t == "Mine now."), "{texts:?}");
    assert!(
        texts.iter().any(|t| t.starts_with("Another agent, \"")),
        "a field of its own for the new second one: {texts:?}"
    );

    page.click("sy-collision-fine");
    until(&page, "the card to go", || {
        !says(&page, "is changed by two agents")
    });
    let quiet = page._core.last_params(method::COLLISIONS_QUIET).unwrap();
    assert_eq!(quiet, serde_json::json!({"id": "c1", "scope": "pair"}));
    page.close();
}

fn type_request(page: &Page, id: &str) -> TypeRequest {
    TypeRequest {
        reason: app_core::limits::TypeReason::LimitReset,
        type_id: id.into(),
        session_id: page.id.clone(),
        steps: vec![
            Step::Paste("Continue where you stopped.".into()),
            Step::Key("enter".into()),
        ],
        submitted_at: Some(Utc::now() + Duration::seconds(1)),
    }
}

fn typed(page: &Page, request: TypeRequest) -> serde_json::Value {
    let before = asked(page, method::TERMINALS_TYPED);
    crate::limit_typing::type_after(&page.answering, request);
    until(page, "the answer", || {
        asked(page, method::TERMINALS_TYPED) == before + 1
    });
    page._core.last_params(method::TERMINALS_TYPED).unwrap()
}

fn the_line_after_a_limit() {
    let stop = LimitStop {
        agent: AgentKind::Claude,
        window: Some(LimitWindowId::FiveHours),
        resets_at: Some(Utc::now() + Duration::hours(2)),
        continued: 0,
    };
    let page = page(|data| {
        data.sessions[0].limit_stop = Some(stop.clone());
        // The fake Core takes files.
        data.later.on = true;
    });
    until(&page, "the line about the limit", || {
        says(&page, "Limit reached, new at ")
    });
    let not =
        |id: &str, why: &str| serde_json::json!({"type_id": id, "typed": false, "reason": why});
    assert_eq!(
        typed(&page, type_request(&page, "t0")),
        not("t0", "no_terminal")
    );
    let terminal = running_terminal(&page);
    assert_eq!(
        typed(&page, type_request(&page, "t1")),
        serde_json::json!({"type_id": "t1", "typed": true})
    );
    pump_until("the line in the terminal", || {
        screen(&terminal).contains("Continue where you stopped.")
    });

    // A key between the pasted line and Return holds Return back.
    let before = asked(&page, method::TERMINALS_TYPED);
    crate::limit_typing::type_after(&page.answering, type_request(&page, "t2"));
    terminal.feed_child(b"x");
    until(&page, "the answer", || {
        asked(&page, method::TERMINALS_TYPED) == before + 1
    });
    assert_eq!(
        page._core.last_params(method::TERMINALS_TYPED).unwrap(),
        not("t2", "owner_input")
    );

    // And what stays in the line is not typed over.
    assert_eq!(
        typed(&page, type_request(&page, "t3")),
        not("t3", "owner_input")
    );
    terminal.feed_child(b"\r");
    pump_until_idle();
    // Another paste of the app before Return would be sent along with the line.
    let before = asked(&page, method::TERMINALS_TYPED);
    crate::limit_typing::type_after(&page.answering, type_request(&page, "t6"));
    page.answering.terminals().app_pasted(&page.id);
    until(&page, "the answer", || {
        asked(&page, method::TERMINALS_TYPED) == before + 1
    });
    assert_eq!(
        page._core.last_params(method::TERMINALS_TYPED).unwrap(),
        not("t6", "owner_input")
    );
    terminal.feed_child(b"\r");
    pump_until_idle();
    let mut late = type_request(&page, "t4");
    late.submitted_at = None;
    assert_eq!(typed(&page, late), not("t4", "failed"));

    // Files dropped or pasted onto the terminal are text in the line: from the drop on, also
    // while Core still copies them, and after their paths are pasted.
    terminal.feed_child(b"\r");
    let file = std::path::PathBuf::from("/home/sam/shot.png");
    let given = crate::attach_ui::Given::Files(vec![file]);
    crate::attach_ui::give(&page.ctx, &page.terminals, &page.id, given);
    assert_eq!(
        typed(&page, type_request(&page, "drop-1")),
        not("drop-1", "owner_input")
    );
    pump_until("the path in the terminal", || {
        screen(&terminal).replace('\n', "").contains("shot.png")
    });
    assert_eq!(
        typed(&page, type_request(&page, "drop-2")),
        not("drop-2", "owner_input")
    );
    set_session(&page, |s| s.limit_stop = None);
    assert_eq!(
        typed(&page, type_request(&page, "t5")),
        not("t5", "no_mark")
    );
    page.close();
}

/// A wind-down and the check of an empty line need no limit. A wind-down stops when the switch
/// has moved past the agent's last words.
pub(crate) fn the_wind_down_and_the_empty_check() {
    let page = page(|_| {});
    let terminal = running_terminal(&page);
    let request = |id: &str, reason: limits::TypeReason, steps: Vec<Step>| TypeRequest {
        reason,
        type_id: id.into(),
        session_id: page.id.clone(),
        steps,
        submitted_at: Some(Utc::now() + Duration::seconds(1)),
    };
    let typed_ok = |id: &str| serde_json::json!({"type_id": id, "typed": true});
    // The check types nothing, whatever steps come with it.
    let stray = vec![Step::Paste("Not for this.".into())];
    assert_eq!(
        typed(&page, request("c1", limits::TypeReason::CheckEmpty, stray)),
        typed_ok("c1")
    );
    // The program in the terminal started after the last message: what it shows is not known.
    let mut late = request("c2", limits::TypeReason::CheckEmpty, vec![]);
    late.submitted_at = Some(Utc::now() - Duration::hours(1));
    assert_eq!(
        typed(&page, late),
        serde_json::json!({"type_id": "c2", "typed": false, "reason": "failed"})
    );
    let line = || {
        vec![
            Step::Paste("Switching now.".into()),
            Step::Key("enter".into()),
        ]
    };
    // Nothing is typed before the first step unless a switch waits for the end of the turn.
    let waiting = |phase: SwitchPhase| {
        set_session(&page, |s| {
            s.switching = Some(Switching {
                to: AgentKind::Codex,
                phase,
                gaps: vec![],
                by_itself: false,
            })
        })
    };
    let failed = |id: &str| serde_json::json!({"type_id": id, "typed": false, "reason": "failed"});
    assert_eq!(
        typed(&page, request("w0", limits::TypeReason::WindDown, line())),
        failed("w0")
    );
    waiting(SwitchPhase::Asks);
    assert_eq!(
        typed(&page, request("w00", limits::TypeReason::WindDown, line())),
        failed("w00")
    );
    waiting(SwitchPhase::Finishing);
    assert_eq!(
        typed(&page, request("w1", limits::TypeReason::WindDown, line())),
        typed_ok("w1")
    );
    pump_until("the line in the terminal", || {
        screen(&terminal).contains("Switching now.")
    });
    assert!(!screen(&terminal).contains("Not for this."));

    // The switch starts between the pasted line and Return: Return is held back.
    let before = asked(&page, method::TERMINALS_TYPED);
    crate::limit_typing::type_after(
        &page.answering,
        request("w2", limits::TypeReason::WindDown, line()),
    );
    set_session(&page, |s| {
        s.switching = Some(Switching {
            to: AgentKind::Codex,
            phase: SwitchPhase::Reading,
            gaps: vec![],
            by_itself: false,
        })
    });
    until(&page, "the answer", || {
        asked(&page, method::TERMINALS_TYPED) == before + 1
    });
    assert_eq!(
        page._core.last_params(method::TERMINALS_TYPED).unwrap(),
        serde_json::json!({"type_id": "w2", "typed": false, "reason": "failed"})
    );

    // The check asked after the owner began a line: it is not empty.
    terminal.feed_child(b"x");
    assert_eq!(
        typed(&page, request("c3", limits::TypeReason::CheckEmpty, vec![])),
        serde_json::json!({"type_id": "c3", "typed": false, "reason": "owner_input"})
    );
    page.close();
}

/// A dialog that the terminal shows, though Core names no question: nothing is typed, for any reason.
pub(crate) fn refused_while_a_dialog_is_shown() {
    let page = page(|_| {});
    let _terminal = running_terminal(&page);
    set_session(&page, |s| {
        s.waiting_reason = Some(WaitingReason::Terminal);
        s.question = None;
        s.limit_stop = Some(LimitStop {
            agent: AgentKind::Claude,
            window: Some(LimitWindowId::FiveHours),
            resets_at: Some(Utc::now() + Duration::hours(2)),
            continued: 0,
        });
    });
    // A switch waits, so it is the dialog that refuses the wind-down.
    set_session(&page, |s| {
        s.switching = Some(Switching {
            to: AgentKind::Codex,
            phase: SwitchPhase::Finishing,
            gaps: vec![],
            by_itself: false,
        })
    });
    let request = |id: &str, reason: limits::TypeReason, steps: Vec<Step>| TypeRequest {
        reason,
        type_id: id.into(),
        session_id: page.id.clone(),
        steps,
        submitted_at: Some(Utc::now() + Duration::seconds(1)),
    };
    let refused = |id: &str| serde_json::json!({"type_id": id, "typed": false, "reason": "failed"});
    let line = || {
        vec![
            Step::Paste("Switching now.".into()),
            Step::Key("enter".into()),
        ]
    };
    assert_eq!(
        typed(&page, request("c2", limits::TypeReason::CheckEmpty, vec![])),
        refused("c2")
    );
    assert_eq!(
        typed(&page, request("w3", limits::TypeReason::WindDown, line())),
        refused("w3")
    );
    assert_eq!(
        typed(&page, request("r2", limits::TypeReason::LimitReset, line())),
        refused("r2")
    );
    page.close();
}

fn the_limits_and_their_switches() {
    let page = page(|_| {});
    until(&page, "the limits", || {
        page.controller.snapshot().limits.is_some() && page.controller.snapshot().settings.is_some()
    });
    let card = LimitsCard::new(page.ctx.clone());
    let window = gtk::Window::new();
    window.set_default_size(600, 700);
    window.set_child(Some(&card.root));
    window.present();
    let root: gtk::Widget = card.root.clone().upcast();
    let follow = |what: &str, done: &dyn Fn() -> bool| {
        pump_until(what, || {
            card.refresh(&page.controller.snapshot());
            done()
        });
        pump_until_idle();
    };
    follow("the rows", &|| says_in(&root, "Claude Code, 5 hours"));
    assert!(says_in(&root, "78%") && says_in(&root, "at this speed full at "));
    assert!(says_in(
        &root,
        "Claude Code on studio does not tell how much is left"
    ));
    assert!(says_in(&root, "Claude Code, other window on studio"));
    assert!(says_in(&root, "limit reached"));
    assert!(says_in(&root, "1 agent would go on at "));
    assert!(says_in(&root, "Credits left: no"));
    let switch = |name: &str| named(&root, name).downcast::<gtk::Switch>().unwrap();
    // Two changed at once: the second must not put the first back.
    switch("sy-limit-continue").set_active(true);
    switch("sy-limit-suggest").set_active(true);
    // Not to be turned back before its save is answered: that would end as it was first turned.
    assert!(!switch("sy-limit-continue").is_sensitive());
    assert!(!switch("sy-limit-suggest").is_sensitive());
    follow("both to be answered", &|| {
        switch("sy-limit-continue").is_sensitive() && switch("sy-limit-suggest").is_sensitive()
    });
    follow("both to be saved", &|| {
        page.controller
            .snapshot()
            .settings
            .is_some_and(|s| s.continue_after_limit && s.suggest_agent_by_limits)
    });
    assert!(switch("sy-limit-continue").is_active() && switch("sy-limit-suggest").is_active());
    assert_eq!(
        limits::suggested(&page.controller.snapshot()),
        Some(AgentKind::Codex)
    );
    follow("the waiting line", &|| {
        says_in(&root, "1 agent goes on at ")
    });
    window.destroy();
    page.close();
}

fn the_sidebar_settings_and_new_agent() {
    let page = page(|data| {
        data.sessions[0].circles = circles();
        data.watch.as_mut().unwrap().limits.suggested_agent = Some(AgentKind::Codex);
        data.settings.suggest_agent_by_limits = true;
    });
    let sidebar = crate::sidebar::Sidebar::new(page.ctx.clone());
    let settings = crate::settings::SettingsView::new(page.ctx.clone());
    let both = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    both.append(&sidebar.root);
    both.append(&settings.root);
    let window = gtk::Window::new();
    window.set_default_size(1100, 900);
    window.set_child(Some(&both));
    window.present();
    let side: gtk::Widget = sidebar.root.clone().upcast();
    pump_until("the sidebar", || {
        sidebar.refresh(&page.controller.snapshot());
        says_in(&side, "Seems to go in circles")
            && says_in(&side, "src/client.rs")
            && says_in(&side, "Limits  Claude 78%")
    });
    // A generated file is not listed there.
    assert!(!says_in(&side, "Cargo.lock"));
    named(&side, "sy-side-collision")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();

    settings.show_page(crate::ctx::SettingsPage::General);
    let general: gtk::Widget = settings.root.clone().upcast();
    pump_until("the settings", || {
        settings.refresh(&page.controller.snapshot());
        says_in(&general, "Notify when an agent seems to go in circles")
    });
    assert!(says_in(&general, "Notify about the limits of the plans"));
    assert!(says_in(&general, limits::CONTINUE_SWITCH));
    assert!(says_in(&general, limits::SUGGEST_SWITCH));

    // Changed in the card: the page that is open says so too.
    let row = |title: &str| {
        all(&general, &|w| {
            w.downcast_ref::<adw::SwitchRow>()
                .is_some_and(|r| r.title() == title)
        })[0]
            .clone()
            .downcast::<adw::SwitchRow>()
            .unwrap()
    };
    assert!(!row(limits::CONTINUE_SWITCH).is_active());
    assert!(row(limits::SUGGEST_SWITCH).is_active());
    let card = LimitsCard::new(page.ctx.clone());
    let cards = gtk::Window::new();
    cards.set_child(Some(&card.root));
    cards.present();
    let in_card: gtk::Widget = card.root.clone().upcast();
    card.refresh(&page.controller.snapshot());
    for name in ["sy-limit-continue", "sy-limit-suggest"] {
        let switch = named(&in_card, name).downcast::<gtk::Switch>().unwrap();
        switch.set_active(!switch.is_active());
    }
    pump_until("the page to follow", || {
        settings.refresh(&page.controller.snapshot());
        row(limits::CONTINUE_SWITCH).is_active() && !row(limits::SUGGEST_SWITCH).is_active()
    });
    cards.destroy();
    // Suggesting is on again for the form below.
    named(&in_card, "sy-limit-suggest")
        .downcast::<gtk::Switch>()
        .unwrap()
        .set_active(true);
    pump_until("the suggestion", || {
        limits::suggested(&page.controller.snapshot()) == Some(AgentKind::Codex)
    });

    let dialog = crate::dialogs::new_agent(&page.ctx, &window, "", None);
    pump_until_idle();
    let inside: gtk::Widget = dialog.clone().upcast();
    assert!(says_in(&inside, "Codex has more left"));
    dialog.force_close();
    window.destroy();
    page.close();
}

fn all_the_files_and_the_card_on_usage() {
    let page = page(|_| {});
    until(&page, "the cards", || {
        page.controller.snapshot().collisions.len() == 2
    });
    let window = gtk::Window::new();
    window.set_default_size(900, 800);
    window.present();
    let all_files = crate::collision_views::AllFiles::open(page.ctx.clone(), &window);
    pump_until_idle();
    let dialog = all_files.widget();
    assert!(says_in(&dialog, "src/client.rs") && says_in(&dialog, "Cargo.lock"));
    assert!(says_in(&dialog, crate::collision_views::FOOTNOTE));
    // Nothing is noticed of a generated file, so there is nothing to call fine.
    let fine = all(&dialog, &|w| w.widget_name() == "sy-collision-fine");
    assert_eq!(fine.len(), 1);
    all_files.refresh(&page.controller.snapshot());
    drop(all_files);
    window.destroy();

    let usage = crate::usage::UsageView::new(page.ctx.clone());
    let window = gtk::Window::new();
    window.set_default_size(1100, 900);
    window.set_child(Some(&usage.root));
    window.present();
    let root: gtk::Widget = usage.root.clone().upcast();
    pump_until("the card on Usage", || {
        usage.refresh(&page.controller.snapshot());
        says_in(&root, "Claude Code, 5 hours")
    });
    window.destroy();
    page.close();
}

/// The bars of 0.1.13 and 0.1.14 together, in a window 360 wide, and every page of the settings.
fn all_the_bars_of_an_agent_fit_a_narrow_window() {
    let page = Page::new(360, |data| {
        let first = data.sessions[0].id.clone();
        let second = data.sessions[1].id.clone();
        data.watch = Some(FakeWatch::sample(&first, &second));
        app_core::testing::enable_copies(data);
        app_core::testing::sample_later(data);
        let s = &mut data.sessions[0];
        s.circles = circles();
        s.copy_removed_at = Some(Utc::now() - Duration::days(1));
    });
    until(&page, "the bars", || {
        named(&page.root(), "sy-copy-bar").is_mapped() && says(&page, "src/client.rs")
    });
    assert!(says(&page, "Its copy was removed on "));
    let (min, ..) = page.view.root.measure(gtk::Orientation::Horizontal, -1);
    assert!(min <= 360, "the page needs {min} pixels");
    let settings = crate::settings::SettingsView::new(page.ctx.clone());
    let window = gtk::Window::new();
    window.set_default_size(360, 700);
    window.set_child(Some(&settings.root));
    window.present();
    for wanted in crate::ctx::SettingsPage::offered(&page.controller.snapshot()) {
        settings.show_page(wanted);
        pump_until_idle();
        settings.refresh(&page.controller.snapshot());
        pump_until_idle();
        let (min, ..) = settings.root.measure(gtk::Orientation::Horizontal, -1);
        assert!(min <= 360, "{} needs {min} pixels", wanted.name());
    }
    window.destroy();
    page.close();
}

fn second_of(page: &Page) -> String {
    page._core.data().sessions[1].id.clone()
}

fn typing_in(page: &Page, field: &gtk::TextView) -> bool {
    field.is_mapped() && page.focus_is_in(field)
}

/// A card that goes while its field is typed in leaves the field, with the keyboard.
fn a_field_stays_when_its_card_goes() {
    let page = page(|_| {});
    let _terminal = running_terminal(&page);
    until(&page, "the card", || {
        says(&page, "is changed by two agents")
    });
    page.click("sy-collision-tell");
    until(&page, "the words", || shown(&page, "sy-tell-text") == 1);
    let field = words(&page);
    let start = text_of(&field);
    page._core.data().watch.as_mut().unwrap().collisions.clear();
    page._core.push_event(&Event::CollisionsChanged {});
    until(&page, "the card to go", || {
        !says(&page, "is changed by two agents")
    });
    assert!(typing_in(&page, &field), "the keyboard stays in the field");
    assert_eq!(text_of(&field), start);
    assert!(says(&page, "To Review retry logic"));
    field.buffer().set_text("Stop, please.");
    until(&page, "another drawing", || true);
    assert!(typing_in(&page, &field));
    // Thrown away: the keyboard does not fall into the terminal.
    page.click("sy-tell-drop");
    until(&page, "the field to go", || {
        shown(&page, "sy-tell-text") == 0
    });
    assert!(!page.focus_is_in(&_terminal));
    page.close();
}

/// Words that are sent while another agent is opened are still sent, and said to be.
fn a_send_ends_without_its_field() {
    let page = page(|data| {
        data.sessions[0].circles = circles();
        data.method_delays.insert(
            method::SESSIONS_TELL.into(),
            std::time::Duration::from_millis(300),
        );
    });
    let terminal = running_terminal(&page);
    until(&page, "the bar", || shown(&page, "sy-circles-tell") == 1);
    page.click("sy-circles-tell");
    words(&page).buffer().set_text("Try port 8081.");
    page.click("sy-tell-send");
    let second = second_of(&page);
    page.view.select(&second, None, &page.controller.snapshot());
    let key = app_core::tell::circles_key(&page.id);
    pump_until("the send to end", || !page.ctx.tells.borrow().sending(&key));
    assert!(page.said().iter().any(|t| t.starts_with("Sent to ")));
    assert!(!page.ctx.tells.borrow().has_typed(), "nothing is unsent");
    pump_until("the words in the terminal", || {
        screen(&terminal).contains("Try port 8081.")
    });
    page.close();
}

/// A change of an agent's state draws only what changed, never the field that is typed in.
fn a_change_of_state_leaves_the_field_alone() {
    let page = page(|_| {});
    until(&page, "the card", || {
        says(&page, "is changed by two agents")
    });
    page.click("sy-collision-tell");
    until(&page, "the words", || shown(&page, "sy-tell-text") == 1);
    let field = words(&page);
    field.buffer().set_text("Half a sen");
    // Any loss of the keyboard counts, also one that is put right at once.
    let left = std::rc::Rc::new(std::cell::Cell::new(0));
    let focus = gtk::EventControllerFocus::new();
    let counted = left.clone();
    focus.connect_leave(move |_| counted.set(counted.get() + 1));
    field.add_controller(focus);
    let window = field.root().and_downcast::<gtk::Window>().unwrap();
    window.present();
    field.grab_focus();
    // Over a window of its own: a dialog over the page would take the keyboard itself.
    let (aside, over) = (gtk::Window::new(), gtk::Box::default());
    aside.set_child(Some(&over));
    aside.present();
    let all_files = crate::collision_views::AllFiles::open(page.ctx.clone(), &over);
    pump_until_idle();
    let list = all_files.widget();
    field.grab_focus();
    left.set(0);
    for at in [2usize, 1] {
        let session = {
            let mut data = page._core.data();
            data.sessions[at].state = SessionState::Review;
            data.sessions[at].clone()
        };
        page._core
            .push_event(&Event::SessionChanged(session.clone()));
        until(&page, "the change", || {
            page.controller.snapshot().agents.get(&session.id) == Some(&session)
        });
        all_files.refresh(&page.controller.snapshot());
        assert!(typing_in(&page, &field), "change of agent {at}");
        assert_eq!(left.get(), 0, "the field never lost the keyboard");
    }
    // The card of the generated file names the same agents and was drawn again; one that did not
    // change keeps its widgets.
    let show = all(&list, &|w| w.widget_name() == "sy-collision-diff")[1].clone();
    let before = show.is_ancestor(&list);
    page._core.data().watch.as_mut().unwrap().collisions[0].path = "src/other.rs".into();
    page._core.push_event(&Event::CollisionsChanged {});
    until(&page, "the new path", || says(&page, "src/other.rs"));
    all_files.refresh(&page.controller.snapshot());
    assert!(before && show.is_ancestor(&list), "the other card was kept");
    assert!(typing_in(&page, &field));
    aside.destroy();
    page.close();
}

/// "Tell the second one" in the list of all files ends in the field, not in the terminal.
fn the_list_of_all_files_leads_to_the_field() {
    let page = page(|_| {});
    let second = second_of(&page);
    until(&page, "the cards", || {
        page.controller.snapshot().collisions.len() == 2
    });
    page.view.select(&second, None, &page.controller.snapshot());
    page.terminals
        .run_for_test(&second, vec!["sleep".into(), "60".into()]);
    pump_until_idle();
    page.view
        .select(&page.id, None, &page.controller.snapshot());
    pump_until_idle();
    let all_files = crate::collision_views::AllFiles::open(page.ctx.clone(), &page.view.root);
    pump_until_idle();
    named(&all_files.widget(), "sy-collision-tell")
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    // What the window does with the command.
    page.view.select(&second, None, &page.controller.snapshot());
    pump_until_idle();
    assert!(
        page.focus_is_in(&words(&page)),
        "the field has the keyboard"
    );
    page.close();
}

/// Nothing above the terminal makes the window wider than a narrow one.
fn everything_fits_a_narrow_window() {
    let page = page(|data| {
        data.sessions[0].circles = circles();
        let watch = data.watch.as_mut().unwrap();
        for side in &mut watch.collisions[0].sides {
            side.ranges = (1..40).map(|n| [n * 100, n * 100 + 12]).collect();
        }
    });
    until(&page, "the bar and the card", || {
        says(&page, "is changed by two agents") && shown(&page, "sy-circles-tell") == 1
    });
    page.click("sy-circles-tell");
    page.click("sy-collision-tell");
    until(&page, "both fields", || shown(&page, "sy-tell-text") == 2);
    let watch = page.view.watch().root.clone();
    let (min, ..) = watch.measure(gtk::Orientation::Horizontal, -1);
    assert!(min <= 360, "{min} wide");
    page.close();
}

pub(crate) fn circles_collisions_and_limits() {
    all_the_bars_of_an_agent_fit_a_narrow_window();
    a_field_stays_when_its_card_goes();
    a_send_ends_without_its_field();
    a_change_of_state_leaves_the_field_alone();
    the_list_of_all_files_leads_to_the_field();
    everything_fits_a_narrow_window();
    words_for_an_agent_in_circles();
    the_tries_of_one_agent();
    two_agents_on_one_file();
    the_line_after_a_limit();
    the_wind_down_and_the_empty_check();
    refused_while_a_dialog_is_shown();
    the_limits_and_their_switches();
    the_sidebar_settings_and_new_agent();
    all_the_files_and_the_card_on_usage();
}
