//! What the desktop's search opens, and its switches in Settings.
//!
//! A test that needs GTK or the environment runs in a process of its own: GTK belongs to the
//! thread that initialised it, and the environment is only safe to change while one thread does.

use crate::ctx::UiCommand;
use crate::panel_tests::{all, named};
use crate::place_open::{self, command, read};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::window::MainWindow;
use adw::prelude::*;
use app_core::client::ClientConfig;
use app_core::controller::Controller;
use app_core::testing::{sample_data, FakeCore, FakeData};
use gtk::gio;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use switchyard_proto::{Place, CAPABILITY_LAUNCHER};

const CHILD: &str = "SWITCHYARD_PLACE_TEST";
const GONE: &str = "That agent is not there any more.";

/// Runs `body` in a process of this test binary, with `env`, a home of its own and no bus.
fn alone(name: &str, env: &[(&str, &str)], body: impl FnOnce()) {
    if std::env::var(CHILD).as_deref() == Ok(name) {
        return body();
    }
    let home = tempfile::tempdir().unwrap();
    let mut run = std::process::Command::new(std::env::current_exe().unwrap());
    run.args(["--exact", &format!("place_tests::{name}")])
        .args(["--test-threads=1", "--nocapture"])
        .env(CHILD, name)
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
    for dir in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME"] {
        run.env(dir, home.path());
    }
    let out = run.envs(env.iter().copied()).output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn gtk_here() {
    gtk::init().expect("this test needs a display: run it under xvfb-run");
    adw::init().unwrap();
    gtk::Settings::default()
        .unwrap()
        .set_gtk_enable_animations(false);
}

/// The real main window over the stand-in Core.
struct App {
    core: FakeCore,
    controller: Controller,
    win: Rc<MainWindow>,
    _dir: tempfile::TempDir,
}

impl App {
    fn new(edit: impl FnOnce(&mut FakeData)) -> App {
        let app = App::without_core(edit);
        app.controller.start();
        app
    }

    /// As `new`, before the app has spoken to Core.
    fn without_core(edit: impl FnOnce(&mut FakeData)) -> App {
        gtk_here();
        let app = adw::Application::builder()
            .application_id("com.rcsslabs.switchyard.test")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("core.sock");
        let mut data = sample_data();
        edit(&mut data);
        let core = FakeCore::start(&socket, data);
        let controller = Controller::new(ClientConfig::new(&socket));
        let win = MainWindow::new(&app, controller.clone());
        win.present();
        App {
            core,
            controller,
            win,
            _dir: dir,
        }
    }

    fn open(&self, place: &str, text: &str, first_start: bool) {
        let place = Place::parse(place).unwrap();
        place_open::open(&self.win, &self.controller, place, text.into(), first_start);
    }

    fn open_within(&self, place: &str, wait: Duration) {
        let place = Place::parse(place).unwrap();
        let (win, core) = (&self.win, &self.controller);
        place_open::open_within(win, core, place, String::new(), false, wait);
    }

    fn asked(&self, method: &str) -> usize {
        let called = self.core.methods_called();
        called.iter().filter(|m| *m == method).count()
    }

    /// Whether the item was read, as a click on it does.
    fn read_item(&self, id: &str) -> bool {
        let data = self.core.data();
        data.requests
            .iter()
            .any(|(m, p)| m == "inbox.open" && p["id"] == id)
    }

    fn widgets(&self, matching: impl Fn(&gtk::Widget) -> bool) -> Vec<gtk::Widget> {
        all(self.win.window.upcast_ref(), &matching)
    }

    fn says(&self, words: &str) -> bool {
        !self
            .widgets(|w| {
                w.downcast_ref::<gtk::Label>()
                    .is_some_and(|l| l.label() == words)
            })
            .is_empty()
    }
}

/// The first prompt of a New agent form.
fn prompt(dialog: &adw::Dialog) -> gtk::TextBuffer {
    all(dialog.upcast_ref(), &|w| w.is::<gtk::TextView>())[0]
        .downcast_ref::<gtk::TextView>()
        .unwrap()
        .buffer()
}

fn words(buffer: &gtk::TextBuffer) -> String {
    let (start, end) = buffer.bounds();
    buffer.text(&start, &end, true).into()
}

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../crates/proto/tests/fixtures/launcher.json"
    ))
    .unwrap()
}

#[test]
fn every_place_of_the_fixture_gives_its_command() {
    let fixture = fixture();
    let good = fixture["places"]["good"].as_array().unwrap();
    assert!(!good.is_empty());
    for case in good {
        let (text, id) = (case["text"].as_str().unwrap(), case["id"].as_str());
        let id = id.unwrap_or_default().to_string();
        let expected = match case["kind"].as_str().unwrap() {
            "agent" => vec![UiCommand::OpenAgent(id, None)],
            "ask" => vec![UiCommand::AskFromSearch(id)],
            "item" => vec![UiCommand::OpenItem(id)],
            "new" => vec![UiCommand::NewAgentWith("fix it".into())],
            "questions" => vec![UiCommand::OpenQuestions],
            "show" => vec![],
            kind => panic!("a kind this test does not know: {kind}"),
        };
        let (place, words) = read(text, "fix it").expect(text);
        assert_eq!(
            format!("{:?}", command(&place, &words)),
            format!("{expected:?}"),
            "{text}"
        );
    }
}

#[test]
fn a_bad_place_gives_none() {
    let fixture = fixture();
    let bad = fixture["places"]["bad"].as_array().unwrap();
    assert!(!bad.is_empty());
    for text in bad {
        let text = text.as_str().unwrap();
        assert!(read(text, "words").is_none(), "{text:?}");
    }
}

#[test]
fn the_environment_is_emptied_after_reading() {
    let env = [
        ("SWITCHYARD_OPEN", "item:github:acme/webshop#12"),
        ("SWITCHYARD_OPEN_TEXT", "two\nlines"),
    ];
    alone("the_environment_is_emptied_after_reading", &env, || {
        let (place, text) = place_open::from_env().unwrap();
        assert_eq!(place, Place::Item("github:acme/webshop#12".into()));
        assert_eq!(text, "two lines");
        for name in ["SWITCHYARD_OPEN", "SWITCHYARD_OPEN_TEXT"] {
            assert!(std::env::var_os(name).is_none(), "{name}");
        }
        assert!(place_open::from_env().is_none());
        // What is no place leaves nothing behind either.
        std::env::set_var("SWITCHYARD_OPEN", "run:1");
        std::env::set_var("SWITCHYARD_OPEN_TEXT", "x");
        assert!(place_open::from_env().is_none());
        assert!(std::env::var_os("SWITCHYARD_OPEN").is_none());
        assert!(std::env::var_os("SWITCHYARD_OPEN_TEXT").is_none());
    });
}

#[test]
fn the_action_cleans_what_it_is_given() {
    let taken: Rc<RefCell<Vec<(Place, String)>>> = Rc::default();
    let record = taken.clone();
    let action = place_open::action(move |place, text| record.borrow_mut().push((place, text)));
    assert_eq!(action.name(), "open-place");
    let long = format!("a\nb\u{1b}{}", "c".repeat(5000));
    action.activate(Some(&("new", long.as_str()).to_variant()));
    action.activate(Some(&("agent:a/b", "words").to_variant()));
    let taken = taken.borrow();
    assert_eq!(taken[0].0, Place::New);
    assert!(taken[0].1.starts_with("a bccc"));
    assert_eq!(taken[0].1.chars().count(), 2000);
    assert_eq!(taken[1], (Place::Show, String::new()));
}

#[test]
fn new_agent_fills_the_form_and_starts_nothing() {
    alone("new_agent_fills_the_form_and_starts_nothing", &[], || {
        let app = App::new(|_| {});
        app.open("new", "fix the login", true);
        pump_until("the form", || app.win.window.visible_dialog().is_some());
        let first = app.win.window.visible_dialog().unwrap();
        let draft = prompt(&first);
        assert_eq!(words(&draft), "fix the login");
        draft.set_text("my own draft");
        // A second search does not take the draft away: its form lies over it.
        app.open("new", "other words", false);
        pump_until("the second form", || {
            app.win.window.visible_dialog().as_ref() != Some(&first)
        });
        let second = app.win.window.visible_dialog().unwrap();
        assert_eq!(words(&prompt(&second)), "other words");
        // Closed only once it is on screen: before that, under load, closing it does nothing.
        pump_until("the second form on screen", || second.is_mapped());
        pump_until_idle();
        second.force_close();
        pump_until("the first form again", || {
            app.win.window.visible_dialog().as_ref() == Some(&first)
        });
        assert_eq!(words(&draft), "my own draft");
        let called = app.core.methods_called();
        for method in ["sessions.create", "settings.save"] {
            assert!(!called.iter().any(|m| m == method), "{method}");
        }
        app.controller.stop();
    });
}

#[test]
fn an_item_with_a_colon_in_its_id_is_opened() {
    alone("an_item_with_a_colon_in_its_id_is_opened", &[], || {
        let id = "github:acme/web shop#12";
        let app = App::new(|data| data.inbox.last_mut().unwrap().id = id.into());
        app.open(&format!("item:{id}"), "", true);
        pump_until("the item to be read", || {
            app.core
                .last_params("inbox.open")
                .is_some_and(|p| p.to_string().contains(id))
        });
        app.controller.stop();
    });
}

#[test]
fn a_gone_agent_is_said() {
    alone("a_gone_agent_is_said", &[], || {
        for (place, first_start) in [("agent:not-there", true), ("ask:not-there", false)] {
            let app = App::new(|_| {});
            app.open(place, "", first_start);
            pump_until("it to be said", || app.says(GONE));
            assert!(app.win.window.is_visible());
            app.controller.stop();
            app.win.window.destroy();
        }
    });
}

fn group_of(
    edit: impl FnOnce(&mut FakeData),
    capable: bool,
) -> (
    FakeCore,
    Controller,
    adw::PreferencesGroup,
    gtk::Window,
    tempfile::TempDir,
) {
    gtk_here();
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), edit);
    pump_until("the settings", || controller.snapshot().settings.is_some());
    let mut state = controller.snapshot();
    if capable {
        state.capabilities.push(CAPABILITY_LAUNCHER.into());
    }
    let group = crate::desktop_search::group(&ctx, &state);
    let window = gtk::Window::new();
    window.set_child(Some(&group));
    window.present();
    pump_until_idle();
    (core, controller, group, window, dir)
}

fn switch(group: &adw::PreferencesGroup, name: &str) -> adw::SwitchRow {
    named(group.upcast_ref(), name).downcast().unwrap()
}

#[test]
fn the_group_saves_only_its_key() {
    alone("the_group_saves_only_its_key", &[], || {
        let (core, controller, group, _window, _dir) = group_of(|_| {}, true);
        let agents = switch(&group, "sy-setting-search-agents");
        let inbox = switch(&group, "sy-setting-search-inbox");
        assert_eq!(group.title(), "Desktop search");
        assert_eq!(
            agents.subtitle().unwrap(),
            "Their names, ticket keys, projects and branches show as you type. \
             A name can be a ticket's title that somebody else wrote."
        );
        assert!(agents.is_active() && !inbox.is_active() && inbox.is_sensitive());
        let saved = || {
            let data = core.data();
            data.requests
                .iter()
                .filter(|(m, _)| m == "settings.save")
                .map(|(_, p)| p.clone())
                .collect::<Vec<_>>()
        };
        let both = |agents: bool, inbox: bool| json!({"settings": {"launcher": {"agents": agents, "inbox": inbox}}});
        assert!(saved().is_empty());
        inbox.set_active(true);
        pump_until("the first save", || saved().len() == 1);
        assert_eq!(saved()[0], both(true, true));
        agents.set_active(false);
        pump_until("the second save", || saved().len() == 2);
        pump_until_idle();
        assert_eq!(saved()[1], both(false, false));
        assert!(!inbox.is_active() && !inbox.is_sensitive());
        assert_eq!(saved().len(), 2, "one save for one press");
        agents.set_active(true);
        pump_until("the third save", || saved().len() == 3);
        assert_eq!(saved()[2], both(true, false));
        assert!(inbox.is_sensitive());
        controller.stop();
    });
}

#[test]
fn the_group_shows_what_is_stored() {
    alone("the_group_shows_what_is_stored", &[], || {
        let (core, controller, group, _window, _dir) = group_of(
            |data| {
                data.settings.launcher.agents = false;
                data.settings.launcher.inbox = true;
            },
            true,
        );
        let inbox = switch(&group, "sy-setting-search-inbox");
        assert!(!switch(&group, "sy-setting-search-agents").is_active());
        assert!(!inbox.is_active() && !inbox.is_sensitive());
        assert!(!core.methods_called().iter().any(|m| m == "settings.save"));
        controller.stop();
    });
}

#[test]
fn the_group_is_absent_for_an_older_core() {
    alone("the_group_is_absent_for_an_older_core", &[], || {
        let (_core, controller, group, _window, _dir) = group_of(|_| {}, false);
        assert!(!group.is_visible());
        controller.stop();
    });
}

/// Runs the main loop for this long.
fn pump_for(time: Duration) {
    let end = Instant::now() + time;
    pump_until("the time to pass", || Instant::now() >= end);
}

#[test]
fn a_given_text_reaches_no_program_until_the_owner_edits_it() {
    let name = "a_given_text_reaches_no_program_until_the_owner_edits_it";
    alone(name, &[], || {
        let app = App::new(|_| {});
        app.open("new", "please fix the login page of the shop", true);
        pump_until("the form", || app.win.window.visible_dialog().is_some());
        let form = app.win.window.visible_dialog().unwrap();
        pump_for(Duration::from_millis(2500));
        assert_eq!(app.asked("workspace.suggest"), 0);
        // Choosing a computer is no edit of the words.
        let host = named(form.upcast_ref(), "sy-new-host")
            .downcast::<adw::ComboRow>()
            .unwrap();
        assert!(host.model().unwrap().n_items() > 1);
        host.set_selected(1);
        pump_until_idle();
        host.set_selected(0);
        pump_for(Duration::from_millis(2500));
        assert_eq!(app.asked("workspace.suggest"), 0);
        let words = prompt(&form);
        words.insert(&mut words.end_iter(), " today");
        pump_until("the suggestion", || app.asked("workspace.suggest") == 1);
        app.controller.stop();
    });
}

#[test]
fn a_finish_question_keeps_its_agent() {
    alone("a_finish_question_keeps_its_agent", &[], || {
        let ids: Vec<String> = sample_data()
            .sessions
            .iter()
            .filter(|s| {
                s.workspace_kind != switchyard_proto::WorkspaceKind::Scratch
                    && s.state != switchyard_proto::SessionState::Done
            })
            .map(|s| s.id.clone())
            .take(2)
            .collect();
        let (asked_about, other) = (ids[0].clone(), ids[1].clone());
        let app = App::new(|_| {});
        app.open(&format!("agent:{asked_about}"), "", true);
        let finish = || {
            app.widgets(|w| {
                w.downcast_ref::<gtk::Button>()
                    .is_some_and(|b| b.label().as_deref() == Some("Finish..."))
                    && w.is_mapped()
            })
        };
        pump_until("the page of the agent", || !finish().is_empty());
        finish()[0]
            .downcast_ref::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        pump_until("the question", || app.win.window.visible_dialog().is_some());
        let question = app.win.window.visible_dialog().unwrap();
        app.open(&format!("agent:{other}"), "", false);
        pump_until_idle();
        assert_eq!(app.win.window.visible_dialog().as_ref(), Some(&question));
        assert_eq!(app.asked("sessions.finish"), 0);
        question.emit_by_name::<()>("response", &[&"confirm"]);
        pump_until("the agent to be finished", || {
            app.asked("sessions.finish") == 1
        });
        let params = app.core.last_params("sessions.finish").unwrap();
        assert_eq!(params["id"], asked_about.as_str());
        app.controller.stop();
    });
}

/// The last item of the sample, which the Inbox would not open by itself.
fn last_item() -> String {
    sample_data().inbox.last().unwrap().id.clone()
}

#[test]
fn a_place_that_waited_too_long_is_dropped() {
    alone("a_place_that_waited_too_long_is_dropped", &[], || {
        assert_eq!(place_open::WAIT, Duration::from_secs(60));
        let id = last_item();
        let app = App::without_core(|_| {});
        app.open_within(&format!("item:{id}"), Duration::from_millis(500));
        pump_for(Duration::from_millis(1500));
        app.controller.start();
        pump_for(Duration::from_secs(2));
        assert!(!app.read_item(&id));
        app.controller.stop();
    });
}

#[test]
fn a_place_is_dropped_when_the_window_is_closed() {
    alone("a_place_is_dropped_when_the_window_is_closed", &[], || {
        let app = App::without_core(|_| {});
        app.open("new", "words", false);
        app.win.window.set_visible(false);
        pump_for(Duration::from_millis(500));
        app.controller.start();
        app.win.window.present();
        pump_for(Duration::from_secs(2));
        assert!(app.win.window.visible_dialog().is_none());
        app.controller.stop();
    });
}

#[test]
fn the_last_place_wins() {
    alone("the_last_place_wins", &[], || {
        let id = last_item();
        let app = App::without_core(|_| {});
        app.open(&format!("item:{id}"), "", false);
        app.open("new", "the second", false);
        app.controller.start();
        pump_until("the form", || app.win.window.visible_dialog().is_some());
        pump_for(Duration::from_secs(1));
        assert!(!app.read_item(&id));
        app.controller.stop();
    });
}

#[test]
fn the_activation_token_of_a_second_start_goes_along() {
    let sent = place_open::hand_over(&Place::Item("jira:DO-1".into()), "", Some("tok".into()));
    assert_eq!(sent.type_().as_str(), "(sava{sv})");
    let data = gtk::glib::VariantDict::new(Some(&sent.child_value(2)));
    for key in ["activation-token", "desktop-startup-id"] {
        assert_eq!(data.lookup::<String>(key).unwrap().as_deref(), Some("tok"));
    }
    let name = sent.child_value(0).get::<String>().unwrap();
    assert_eq!(name, place_open::ACTION);
    let none = place_open::hand_over(&Place::New, "words", None);
    assert_eq!(none.child_value(2).n_children(), 0);
}

#[test]
fn the_activation_token_is_read_although_gtk_takes_it() {
    let name = "the_activation_token_is_read_although_gtk_takes_it";
    alone(name, &[("XDG_ACTIVATION_TOKEN", "abc")], || {
        assert_eq!(place_open::activation_token().as_deref(), Some("abc"));
    });
}

#[test]
fn a_blank_added_to_the_given_text_sends_nothing() {
    let name = "a_blank_added_to_the_given_text_sends_nothing";
    alone(name, &[], || {
        let app = App::new(|_| {});
        app.open("new", "please fix the login page of the shop", true);
        pump_until("the form", || app.win.window.visible_dialog().is_some());
        let words = prompt(&app.win.window.visible_dialog().unwrap());
        words.insert(&mut words.end_iter(), " ");
        words.insert(&mut words.end_iter(), "\n");
        pump_for(Duration::from_millis(2500));
        assert_eq!(app.asked("workspace.suggest"), 0);
        words.insert(&mut words.end_iter(), "now");
        pump_until("the suggestion", || app.asked("workspace.suggest") == 1);
        app.controller.stop();
    });
}

#[test]
fn places_do_not_pile_up_forms() {
    alone("places_do_not_pile_up_forms", &[], || {
        let app = App::new(|_| {});
        pump_until("Core", || app.controller.snapshot().loaded_once);
        pump_until("the settings", || {
            app.controller.snapshot().settings.is_some()
        });
        let forms = || app.win.window.dialogs().n_items();
        let shown = || prompt(&app.win.window.visible_dialog().unwrap());
        for text in ["one", "two", "three"] {
            app.open("new", text, false);
        }
        pump_until("one form", || forms() == 1);
        pump_for(Duration::from_secs(1));
        assert_eq!((forms(), words(&shown())), (1, "three".to_string()));
        // What the owner touched stays, whichever field it was.
        let edited = app.win.window.visible_dialog().unwrap();
        named(edited.upcast_ref(), "sy-new-name")
            .downcast::<adw::EntryRow>()
            .unwrap()
            .set_text("mine");
        app.open("new", "four", false);
        pump_until("a second form", || forms() == 2);
        pump_for(Duration::from_secs(1));
        assert_eq!((forms(), words(&shown())), (2, "four".to_string()));
        assert_eq!(words(&prompt(&edited)), "three");
        app.controller.stop();
    });
}

#[test]
fn one_question_about_unsaved_files_at_a_time() {
    alone("one_question_about_unsaved_files_at_a_time", &[], || {
        let ids: Vec<String> = sample_data()
            .sessions
            .iter()
            .map(|s| s.id.clone())
            .collect();
        let app = App::new(|data| data.tool_files = app_core::testing::sample_tool_files());
        pump_until("Core", || app.controller.snapshot().loaded_once);
        app.win.command(UiCommand::OpenGlobalFiles);
        let rows = || {
            app.widgets(|w| {
                w.is::<gtk::ListBoxRow>() && w.is_mapped() && {
                    let name = w.widget_name();
                    app_core::testing::sample_tool_files()
                        .iter()
                        .any(|f| f.file.id == name)
                }
            })
        };
        pump_until("the files", || !rows().is_empty());
        let row = rows()[0].clone().downcast::<gtk::ListBoxRow>().unwrap();
        row.parent()
            .and_downcast::<gtk::ListBox>()
            .unwrap()
            .emit_by_name::<()>("row-activated", &[&row]);
        let editor = || {
            app.widgets(|w| {
                w.is_mapped()
                    && w.downcast_ref::<gtk::TextView>()
                        .is_some_and(|t| t.is_editable() && t.accepts_tab())
            })
        };
        let text = || {
            editor()[0]
                .downcast_ref::<gtk::TextView>()
                .unwrap()
                .buffer()
        };
        pump_until("the file", || {
            !editor().is_empty() && !words(&text()).is_empty()
        });
        text().insert(&mut text().end_iter(), "mine");
        app.open(&format!("agent:{}", ids[0]), "", false);
        app.open("questions", "", false);
        pump_for(Duration::from_secs(1));
        assert_eq!(app.win.window.dialogs().n_items(), 1);
        let question = app.win.window.visible_dialog().unwrap();
        question.emit_by_name::<()>("response", &[&"discard"]);
        pump_until("the newer place", || {
            !app.widgets(|w| {
                w.downcast_ref::<gtk::Stack>()
                    .and_then(|s| s.visible_child_name())
                    .is_some_and(|name| name == "questions")
            })
            .is_empty()
        });
        app.controller.stop();
    });
}

#[test]
fn a_return_held_from_the_search_answers_nothing() {
    alone("a_return_held_from_the_search_answers_nothing", &[], || {
        let app = App::new(app_core::testing::enable_questions);
        pump_until("the answers to be offered", || {
            app.controller.snapshot().answers_supported
        });
        app.open("ask:q-message", "", true);
        let field = || {
            app.widgets(|w| w.widget_name() == "sy-ask-field" && w.is_mapped())
                .into_iter()
                .next()
                .and_then(|w| w.downcast::<gtk::TextView>().ok())
        };
        pump_until("the question", || field().is_some());
        let field = field().unwrap();
        field.buffer().set_text("a saved draft");
        press_return(&field);
        pump_for(Duration::from_millis(200));
        assert!(app.core.data().answers.is_empty());
        pump_for(Duration::from_millis(600));
        press_return(&field);
        pump_until("the answer", || !app.core.data().answers.is_empty());
        app.controller.stop();
    });
}

fn press_return(widget: &impl IsA<gtk::Widget>) {
    let controllers = widget.observe_controllers();
    for keys in (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .filter_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
    {
        keys.emit_by_name::<bool>(
            "key-pressed",
            &[
                &gtk::glib::translate::IntoGlib::into_glib(gtk::gdk::Key::Return),
                &0u32,
                &gtk::gdk::ModifierType::empty(),
            ],
        );
    }
}

#[test]
fn general_scrolls_in_a_small_window() {
    alone("general_scrolls_in_a_small_window", &[], || {
        let state = std::env::var("XDG_STATE_HOME").unwrap();
        let dir = std::path::Path::new(&state).join("switchyard");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("gnome-view.json"),
            r#"{"window_width":360,"window_height":400}"#,
        )
        .unwrap();
        let app = App::new(|_| {});
        pump_until("the settings", || {
            app.controller.snapshot().settings.is_some()
        });
        app.win
            .command(UiCommand::OpenSettings(crate::ctx::SettingsPage::General));
        let save = || app.widgets(|w| w.widget_name() == "sy-settings-save" && w.is_mapped());
        pump_until("the page", || !save().is_empty());
        pump_for(Duration::from_secs(1));
        assert!(app.win.window.width() <= 400, "{}", app.win.window.width());
        let above = save()[0]
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .expect("the page scrolls");
        let range = above.vadjustment();
        assert!(
            range.upper() > range.page_size() + 100.0,
            "upper {} page {}",
            range.upper(),
            range.page_size()
        );
        app.controller.stop();
    });
}

#[test]
fn a_refused_save_puts_the_switch_back() {
    alone("a_refused_save_puts_the_switch_back", &[], || {
        let (core, controller, group, _window, _dir) = group_of(
            |data| data.failing_methods = vec!["settings.save".into()],
            true,
        );
        let inbox = switch(&group, "sy-setting-search-inbox");
        inbox.set_active(true);
        pump_until("the refusal", || {
            core.methods_called().iter().any(|m| m == "settings.save") && !inbox.is_active()
        });
        assert!(switch(&group, "sy-setting-search-agents").is_active());
        controller.stop();
    });
}

/// As `alone`, on a session bus of its own, where a second start can be another process.
fn alone_on_a_bus(name: &str, body: impl FnOnce()) {
    if std::env::var(CHILD).as_deref() == Ok(name) {
        return body();
    }
    let home = tempfile::tempdir().unwrap();
    let out = std::process::Command::new("dbus-run-session")
        .arg("--")
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", &format!("place_tests::{name}")])
        .args(["--test-threads=1", "--nocapture"])
        .env(CHILD, name)
        .env("HOME", home.path())
        .output()
        .expect("dbus-run-session");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

const SECOND: &str = "second";
const TEST_ID: &str = "com.rcsslabs.switchyard.test";

/// What the second process of `name` does: it hands a place to the first and ends.
fn second_start() {
    let app = adw::Application::builder().application_id(TEST_ID).build();
    let place = Place::Item("jira:DO-1".into());
    let ended = place_open::to_running(&app, &place, "words");
    assert_eq!(ended, Some(gtk::glib::ExitCode::SUCCESS));
}

/// Runs the first app, with or without `open-place`, and a second start against it. Returns what
/// reached the first: "activate", or the action's place and words.
fn two_starts(name: &str, with_action: bool) -> Vec<String> {
    gtk_here();
    let got: Rc<RefCell<Vec<String>>> = Rc::default();
    let app = adw::Application::builder().application_id(TEST_ID).build();
    let record = got.clone();
    app.connect_activate(move |_| record.borrow_mut().push("activate".into()));
    if with_action {
        let record = got.clone();
        app.add_action(&place_open::action(move |place, text| {
            record.borrow_mut().push(format!("{place} {text}"));
        }));
    }
    app.register(gio::Cancellable::NONE).unwrap();
    assert!(!app.is_remote());
    let _held = app.hold();
    let mut second = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("place_tests::{name}")])
        .args(["--test-threads=1", "--nocapture"])
        .env(CHILD, SECOND)
        .spawn()
        .unwrap();
    pump_until("the second start to end", || {
        second.try_wait().unwrap().is_some()
    });
    assert!(second.wait().unwrap().success());
    pump_until("the first to hear it", || !got.borrow().is_empty());
    pump_until_idle();
    let got = got.borrow().clone();
    got
}

#[test]
fn two_starts_hand_the_place_over() {
    let name = "two_starts_hand_the_place_over";
    if std::env::var(CHILD).as_deref() == Ok(SECOND) {
        return second_start();
    }
    alone_on_a_bus(name, || {
        assert_eq!(two_starts(name, true), ["item:jira:DO-1 words"]);
    });
}

#[test]
fn an_older_running_app_is_only_brought_up() {
    let name = "an_older_running_app_is_only_brought_up";
    if std::env::var(CHILD).as_deref() == Ok(SECOND) {
        return second_start();
    }
    alone_on_a_bus(name, || {
        assert_eq!(two_starts(name, false), ["activate"]);
    });
}

#[test]
fn a_waiting_agent_is_opened_at_its_question() {
    alone("a_waiting_agent_is_opened_at_its_question", &[], || {
        let app = App::new(app_core::testing::enable_questions);
        pump_until("the answers to be offered", || {
            app.controller.snapshot().answers_supported
        });
        app.open("agent:q-message", "", true);
        pump_for(Duration::from_secs(1));
        let fields = app.widgets(|w| w.widget_name() == "sy-ask-field" && w.is_mapped());
        let field = fields.first().expect("the question is open");
        let field = field.clone().downcast::<gtk::TextView>().unwrap();
        app.open("agent:q-message", "", false);
        pump_until_idle();
        field.buffer().set_text("a saved draft");
        press_return(&field);
        pump_for(Duration::from_millis(200));
        assert!(app.core.data().answers.is_empty());
        app.controller.stop();
    });
}

#[test]
fn keys_held_over_from_the_search_are_dropped() {
    alone("keys_held_over_from_the_search_are_dropped", &[], || {
        let ids: Vec<String> = sample_data()
            .sessions
            .iter()
            .map(|s| s.id.clone())
            .collect();
        let app = App::new(|_| {});
        pump_until("Core", || app.controller.snapshot().loaded_once);
        app.open(&format!("agent:{}", ids[0]), "", true);
        let guard = || {
            let controllers = app.win.window.observe_controllers();
            (0..controllers.n_items())
                .filter_map(|i| controllers.item(i))
                .filter_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
                .filter(|c| c.name().as_deref() == Some("sy-place-guard"))
                .collect::<Vec<_>>()
        };
        assert_eq!(guard().len(), 1);
        let keys = guard().remove(0);
        // Ahead of the terminal and of every button.
        assert_eq!(keys.propagation_phase(), gtk::PropagationPhase::Capture);
        let code = |key: gtk::gdk::Key| gtk::glib::translate::IntoGlib::into_glib(key);
        let none = gtk::gdk::ModifierType::empty();
        let press = |key| keys.emit_by_name::<bool>("key-pressed", &[&code(key), &0u32, &none]);
        let release = |key| keys.emit_by_name::<()>("key-released", &[&code(key), &0u32, &none]);
        let held = gtk::gdk::Key::Return;
        assert!(press(held));
        pump_for(Duration::from_millis(600));
        assert!(press(held), "still the same press, held");
        assert!(!press(gtk::gdk::Key::a), "a fresh key works");
        release(held);
        assert!(!press(held), "a fresh Return works");
        app.open(&format!("agent:{}", ids[1]), "", false);
        assert_eq!(guard().len(), 1);
        app.controller.stop();
    });
}

#[test]
fn a_page_opened_from_elsewhere_comes_in_front_of_an_open_terminal() {
    alone(
        "a_page_opened_from_elsewhere_comes_in_front_of_an_open_terminal",
        &[],
        || {
            let app = App::new(|_| {});
            let shows = |page: &'static str| {
                !app.widgets(|w| {
                    w.downcast_ref::<gtk::Stack>()
                        .and_then(|s| s.visible_child_name())
                        .is_some_and(|name| name == page)
                })
                .is_empty()
            };
            app.win.command(UiCommand::NewTerminal);
            pump_until("the terminal", || shows("terminal"));
            // A notification, a held question, a connector's settings: each brings its page.
            app.open("questions", "", false);
            pump_until("the questions", || shows("questions"));
            app.win.command(UiCommand::NewTerminal);
            pump_until("the second terminal", || shows("terminal"));
            app.win
                .command(UiCommand::OpenSettings(crate::ctx::SettingsPage::General));
            pump_until("the settings", || shows("settings"));
            app.win.command(UiCommand::NewTerminal);
            pump_until("the third terminal", || shows("terminal"));
            app.win.command(UiCommand::OpenInbox);
            pump_until("the inbox", || shows("inbox"));
            app.controller.stop();
        },
    );
}

#[test]
fn coming_back_to_a_terminal_gives_it_the_keyboard() {
    alone(
        "coming_back_to_a_terminal_gives_it_the_keyboard",
        &[],
        || {
            let app = App::new(|_| {});
            app.win.command(UiCommand::NewTerminal);
            let terminal = || {
                app.widgets(|w| w.is::<vte::Terminal>())
                    .pop()
                    .and_then(|w| w.downcast::<vte::Terminal>().ok())
            };
            pump_until("the terminal", || terminal().is_some());
            app.win.command(UiCommand::OpenInbox);
            pump_until("the inbox", || {
                !app.widgets(|w| w.widget_name() == "terminal:term-1")
                    .is_empty()
            });
            gtk::prelude::GtkWindowExt::set_focus(&app.win.window, gtk::Widget::NONE);
            app.win.command(UiCommand::OpenTerminal("term-1".into()));
            pump_until("the keyboard", || terminal().is_some_and(|t| t.is_focus()));
            app.controller.stop();
        },
    );
}

#[test]
fn a_restart_that_is_said_no_to_leaves_the_pages_working() {
    alone(
        "a_restart_that_is_said_no_to_leaves_the_pages_working",
        &[],
        || {
            let app = App::new(|_| {});
            let shows = |page: &'static str| {
                !app.widgets(|w| {
                    w.downcast_ref::<gtk::Stack>()
                        .and_then(|s| s.visible_child_name())
                        .is_some_and(|name| name == page)
                })
                .is_empty()
            };
            app.win.command(UiCommand::NewTerminal);
            pump_until("the terminal", || shows("terminal"));
            // A terminal is open: the restart asks, once, and "Cancel" leaves it all as it was.
            app.win.command(UiCommand::RestartApp);
            pump_until("the question", || app.win.window.visible_dialog().is_some());
            assert_eq!(app.win.window.dialogs().n_items(), 1);
            let asked = app.win.window.visible_dialog().unwrap();
            crate::plainterm_tests::press(&asked, "Cancel");
            // The answer is what counts: the dialog itself may still be fading out.
            pump_for(Duration::from_millis(500));
            app.open("questions", "", false);
            pump_until("the questions", || shows("questions"));
            let over = app.win.window.visible_dialog();
            assert!(
                over.is_none_or(|dialog| dialog == asked),
                "another question was put over it"
            );
            assert!(app.win.window.dialogs().n_items() <= 1);
            app.controller.stop();
        },
    );
}

/// "Continue with another engine" in an agent's menu, chosen while another page is shown.
#[test]
fn the_menu_of_engines_opens_from_another_page() {
    alone("the_menu_of_engines_opens_from_another_page", &[], || {
        let mut id = String::new();
        let app = App::new(|data| {
            app_core::testing::enable_engine_switch(data);
            data.sessions[0].state = switchyard_proto::SessionState::Running;
            id = data.sessions[0].id.clone();
        });
        app.win.command(UiCommand::OpenQuestions);
        pump_until("the agents", || app.controller.snapshot().loaded_once);
        app.win.command(UiCommand::OpenEngineMenu(id.clone()));
        pump_until("the menu", || {
            !app.widgets(|w| w.widget_name() == "sy-engine-add-codex" && w.is_mapped())
                .is_empty()
        });
        app.controller.stop();
    });
}
