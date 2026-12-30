//! The page "Routines", its form, Settings, Connections and the notice of a proposal against the
//! fake Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::answering::Answering;
use crate::ctx::SettingsPage;
use crate::notify::Notifications;
use crate::notify_tests::Recorded;
use crate::panel_tests::all;
use crate::routines_page::RoutinesPage;
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::settings::SettingsView;
use adw::prelude::*;
use app_core::state::Notice;
use app_core::testing::{enable_routines, routine, FakeData, PROPOSED_AT};
use serde_json::{json, Value};
use std::rc::Rc;
use switchyard_proto::*;

pub fn the_routines() {
    an_older_core_has_neither_page();
    each_button_sends_what_its_card_shows();
    a_proposal_is_never_shown_as_active();
    a_proposal_that_changed_is_shown_anew();
    the_picker_adds_the_server_a_database_goes_through();
    a_saved_connection_has_its_own_calls_and_its_password_is_only_sent();
    a_notice_of_a_proposal_leads_to_it();
    what_cannot_be_read_is_said_and_holds_the_approval();
    the_form_chooses_nothing_by_itself();
    an_answer_waits_when_the_cards_above_change();
    a_lent_connection_is_only_shown();
}

fn off(screen: &Screen, names: &[&str]) {
    for name in names {
        assert!(!screen.get::<gtk::Button>(name).is_sensitive(), "{name}");
    }
}

fn ready(screen: &Screen, names: &[&str]) {
    screen.until("the buttons", |s| {
        names
            .iter()
            .all(|name| s.get::<gtk::Button>(name).is_sensitive())
    });
}

fn an_answer_waits_when_the_cards_above_change() {
    let (screen, _page) = page(|data| {
        two(data);
        let fake = data.routines.as_mut().unwrap();
        fake.list[0].proposal = Some(proposal("morning", "Look at FIX-2."));
    });
    let second = ["sy-routine-approve:r2", "sy-routine-reject:r2"];
    off(&screen, &second);
    ready(&screen, &second);
    screen.press("sy-routine-reject:r1", "the first to be answered", |s| {
        !s.there("sy-routine-proposal:r1")
    });
    off(&screen, &second);
    ready(&screen, &second);
    screen.close();
}

fn a_lent_connection_is_only_shown() {
    let mut held = None;
    let screen = rig(two, |ctx| {
        let tab = crate::servers_tab::ServersTab::new(ctx.clone());
        held = Some(tab.clone());
        let controller = ctx.controller.clone();
        let root = tab.root.clone().upcast();
        (root, Box::new(move || tab.refresh(&controller.snapshot())))
    });
    let agent = screen
        .controller
        .snapshot()
        .agents
        .keys()
        .next()
        .unwrap()
        .clone();
    let mut list = app_core::testing::database_servers();
    list.servers.truncate(1);
    let mut lent = list.servers[0].clone();
    lent.id = "s9".into();
    lent.saved = true;
    list.servers.push(lent);
    screen
        .core
        .data()
        .servers
        .as_mut()
        .unwrap()
        .lists
        .insert(agent.clone(), list);
    held.unwrap().set_agent(&agent);
    screen.until("both rows", |s| s.there("sy-server:s9"));
    let own = screen.words("sy-server:s1");
    assert!(!own.contains("Settings, Connections"), "{own}");
    assert!(screen.there("sy-server-edit:s1"));
    let lent = screen.words("sy-server:s9");
    assert!(
        lent.contains("Saved in Settings, Connections. Change it there."),
        "{lent}"
    );
    for word in ["accept", "open", "try", "edit", "remove"] {
        assert!(!screen.there(&format!("sy-server-{word}:s9")), "{word}");
    }
    screen.close();
}

fn what_cannot_be_read_is_said_and_holds_the_approval() {
    let (screen, _page) = {
        let mut held = None;
        let screen = rig(
            |data| {
                two(data);
                let fake = data.routines.as_mut().unwrap();
                fake.problem = Some(Some("routines.json could not be read.".into()));
                fake.list[1].proposal.as_mut().unwrap().routine.connections = vec!["s1".into()];
                data.failing_methods = vec![method::SAVED_SERVERS_LIST.into()];
            },
            |ctx| {
                let page = RoutinesPage::new(ctx.clone());
                held = Some(page.clone());
                let controller = ctx.controller.clone();
                let root = page.root.clone().upcast();
                (root, Box::new(move || page.refresh(&controller.snapshot())))
            },
        );
        (screen, held.unwrap())
    };
    screen.until("why", |s| s.there("sy-routine-unread"));
    let words = screen.words("sy-routines-file-problem");
    assert!(
        screen
            .get::<gtk::Label>("sy-routines-file-problem")
            .text()
            .contains("routines.json"),
        "{words}"
    );
    pump_until_idle();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    screen.settle();
    assert!(!screen
        .get::<gtk::Button>("sy-routine-approve:r2")
        .is_sensitive());
    // Long enough that only the new names can hold it again.
    off(&screen, &["sy-routine-approve:r2"]);
    assert!(screen
        .get::<gtk::Button>("sy-routine-reject:r2")
        .is_sensitive());
    std::thread::sleep(std::time::Duration::from_millis(1000));
    screen.core.data().failing_methods.clear();
    screen.press("sy-routine-retry:r2", "the names", |s| {
        !s.there("sy-routine-unread")
    });
    off(&screen, &["sy-routine-approve:r2", "sy-routine-reject:r2"]);
    screen.until("Approve", |s| {
        s.get::<gtk::Button>("sy-routine-approve:r2").is_sensitive()
    });
    assert!(!screen.there("sy-routine-unread"));
    screen.close();

    // A list that could not be read is not an empty one.
    let screen = rig(
        |data| {
            enable_routines(data);
            data.failing_methods = vec![METHOD_ROUTINES_LIST.into()];
        },
        |ctx| {
            let page = RoutinesPage::new(ctx.clone());
            let controller = ctx.controller.clone();
            let root = page.root.clone().upcast();
            (root, Box::new(move || page.refresh(&controller.snapshot())))
        },
    );
    screen.until("the error", |s| s.there("sy-routines-error"));
    assert!(!screen.there("sy-routines-none"));
    screen.close();
}

fn the_form_chooses_nothing_by_itself() {
    let (screen, _page) = page(|data| {
        two(data);
        data.routines.as_mut().unwrap().list[0].agent = None;
    });
    screen.click("sy-routine-edit:r1");
    screen.until("the form", |s| s.there("sy-routine-form-name"));
    let repo = || screen.get::<gtk::Entry>("sy-routine-form-repo").text();
    screen
        .get::<gtk::DropDown>("sy-routine-form-place")
        .set_selected(0);
    screen.settle();
    assert_eq!(repo(), "");
    let known = screen.get::<gtk::DropDown>("sy-routine-form-known-repo");
    assert_eq!(known.selected(), 0);
    known.set_selected(1);
    screen.settle();
    let first = screen.controller.snapshot().repos[0].path.clone();
    assert_eq!(repo(), first);
    screen.set("sy-routine-form-repo", "/src/other");
    assert_eq!(known.selected(), 0, "it names what the field holds");
    screen.click("sy-routine-form-save");
    let saved = screen.asked(METHOD_ROUTINES_SAVE)["routine"].clone();
    assert!(saved.get("agent").is_none(), "{saved}");
    assert_eq!(saved["workspace"]["repo_path"], "/src/other");
    screen.close();
}

struct Screen {
    core: app_core::testing::FakeCore,
    controller: app_core::controller::Controller,
    ctx: Rc<crate::ctx::Ctx>,
    window: adw::Window,
    refresh: Box<dyn Fn()>,
    _dir: tempfile::TempDir,
}

/// A change to a routine that the fake lists.
fn proposal(name: &str, prompt: &str) -> RoutineProposal {
    let mut new = app_core::routines::input_of(&routine("r1", name));
    new.prompt = prompt.into();
    RoutineProposal {
        by: "fix".into(),
        at: PROPOSED_AT.parse().unwrap(),
        routine: new,
    }
}

/// `r1` runs; `r2` is only proposed.
fn two(data: &mut FakeData) {
    enable_routines(data);
    let mut proposed = routine("r2", "nightly");
    proposed.approved = false;
    proposed.next_run = None;
    proposed.proposal = Some(proposal("nightly", "Read the logs."));
    if let Some(fake) = data.routines.as_mut() {
        fake.list = vec![routine("r1", "morning <b>"), proposed];
    }
}

fn rig(
    edit: impl FnOnce(&mut FakeData),
    build: impl FnOnce(&Rc<crate::ctx::Ctx>) -> (gtk::Widget, Box<dyn Fn()>),
) -> Screen {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), edit);
    pump_until("the settings", || controller.snapshot().settings.is_some());
    let (root, refresh) = build(&ctx);
    let window = adw::Window::new();
    window.set_default_size(1100, 900);
    window.set_content(Some(&root));
    window.present();
    Screen {
        core,
        controller,
        ctx,
        window,
        refresh,
        _dir: dir,
    }
}

fn page(edit: impl FnOnce(&mut FakeData)) -> (Screen, Rc<RoutinesPage>) {
    let mut held = None;
    let screen = rig(edit, |ctx| {
        let page = RoutinesPage::new(ctx.clone());
        held = Some(page.clone());
        let controller = ctx.controller.clone();
        let root = page.root.clone().upcast();
        (root, Box::new(move || page.refresh(&controller.snapshot())))
    });
    let page = held.unwrap();
    screen.until("the cards and the connections", |s| {
        s.there("sy-routine:r1") && s.controller.snapshot().routines.saved.is_some()
    });
    (screen, page)
}

impl Screen {
    /// The widgets on screen, in the window and in its dialogs.
    fn all(&self, name: &str) -> Vec<gtk::Widget> {
        let windows = gtk::Window::toplevels();
        let of_this = |window: &gtk::Window| {
            std::iter::successors(Some(window.clone()), |w| w.transient_for())
                .any(|w| w == *self.window.upcast_ref::<gtk::Window>())
        };
        (0..windows.n_items())
            .filter_map(|at| windows.item(at).and_downcast::<gtk::Window>())
            .filter(|w| w.is_mapped() && of_this(w))
            .flat_map(|w| {
                all(w.upcast_ref(), &|w| {
                    w.is_mapped() && w.widget_name() == name
                })
            })
            .collect()
    }

    fn there(&self, name: &str) -> bool {
        !self.all(name).is_empty()
    }

    fn get<T: IsA<gtk::Widget>>(&self, name: &str) -> T {
        self.all(name)
            .pop()
            .unwrap_or_else(|| panic!("{name} is not on screen"))
            .downcast()
            .unwrap_or_else(|_| panic!("{name} is something else"))
    }

    fn settle(&self) {
        for _ in 0..3 {
            (self.refresh)();
            pump_until_idle();
        }
    }

    fn until(&self, what: &str, done: impl Fn(&Screen) -> bool) {
        pump_until(what, || {
            (self.refresh)();
            done(self)
        });
        self.settle();
    }

    fn click(&self, name: &str) {
        self.get::<gtk::Button>(name).emit_clicked();
        self.settle();
    }

    /// Clicks and waits no longer than it takes: what holds for a second is still to be seen.
    fn press(&self, name: &str, what: &str, done: impl Fn(&Screen) -> bool) {
        self.get::<gtk::Button>(name).emit_clicked();
        pump_until(what, || {
            (self.refresh)();
            done(self)
        });
    }

    fn set(&self, name: &str, text: &str) {
        self.get::<gtk::Widget>(name)
            .dynamic_cast::<gtk::Editable>()
            .expect("a field")
            .set_text(text);
    }

    /// Every word under the widgets of this name.
    fn words(&self, name: &str) -> String {
        let mut words = Vec::new();
        for widget in self.all(name) {
            for label in all(&widget, &|w| w.is::<gtk::Label>() && w.is_mapped()) {
                words.push(label.downcast::<gtk::Label>().unwrap().text().to_string());
            }
        }
        words.join("\n")
    }

    fn sent(&self, method: &str) -> Option<Value> {
        self.core.last_params(method)
    }

    fn asked(&self, method: &str) -> Value {
        self.until(method, |s| s.sent(method).is_some());
        self.sent(method).unwrap()
    }

    fn answer(&self, response: &str) {
        let asked = || {
            gtk::Window::toplevels()
                .into_iter()
                .filter_map(|w| w.ok().and_downcast::<gtk::Window>())
                .flat_map(|w| all(w.upcast_ref(), &|w| w.is::<adw::AlertDialog>()))
                .filter(|w| w.is_mapped())
                .collect::<Vec<_>>()
        };
        pump_until("the question", || !asked().is_empty());
        let dialog: adw::AlertDialog = asked().pop().unwrap().downcast().unwrap();
        dialog.emit_by_name::<()>("response", &[&response]);
        dialog.force_close();
        self.settle();
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
        pump_until_idle();
    }
}

fn an_older_core_has_neither_page() {
    for offered in [false, true] {
        let screen = rig(
            |data| {
                if offered {
                    two(data);
                }
            },
            |ctx| {
                let sidebar = crate::sidebar::Sidebar::new(ctx.clone());
                let controller = ctx.controller.clone();
                (
                    sidebar.root.clone().upcast(),
                    Box::new(move || sidebar.refresh(&controller.snapshot())),
                )
            },
        );
        if offered {
            screen.until("the row", |s| s.words("routines").contains("Routines"));
            // The proposals are counted beside it.
            assert!(screen.words("routines").contains('1'));
        } else {
            screen.settle();
            assert!(!screen.there("routines"));
        }
        let pages = SettingsPage::offered(&screen.controller.snapshot());
        assert_eq!(pages.contains(&SettingsPage::Connections), offered);
        screen.close();
    }
}

fn each_button_sends_what_its_card_shows() {
    let (screen, _page) = page(two);
    screen
        .get::<gtk::Switch>("sy-routine-on:r1")
        .set_active(false);
    assert_eq!(
        screen.asked(METHOD_ROUTINES_ENABLE),
        json!({"id": "r1", "on": false})
    );
    screen.until("the answer", |s| s.words("sy-routine:r1").contains("Off"));
    screen.click("sy-routine-run:r1");
    assert_eq!(screen.asked(METHOD_ROUTINES_RUN_NOW), json!({"id": "r1"}));
    // The newest runs, and the way to the agent of one.
    let agent = screen
        .controller
        .snapshot()
        .agents
        .keys()
        .next()
        .unwrap()
        .clone();
    screen.core.data().routines.as_mut().unwrap().runs.insert(
        "r1".into(),
        vec![RoutineRun {
            id: "run1".into(),
            routine_id: "r1".into(),
            at: chrono::Utc::now(),
            by_hand: true,
            state: RunState::NeedsYou,
            reason: Some("db1 has no accepted key.".into()),
            session_id: Some(agent.clone()),
            said: None,
        }],
    );
    screen.until("the runs", |s| s.there("sy-routine-runs:r1"));
    screen
        .get::<gtk::Expander>("sy-routine-runs:r1")
        .set_expanded(true);
    screen.until("the run", |s| {
        s.words("sy-routine-past")
            .contains("db1 has no accepted key.")
    });
    assert!(screen.words("sy-routine-past").contains("Needs you"));
    screen.click(&format!("sy-routine-open:{agent}"));
    let commanded = screen.ctx.commanded.borrow().clone();
    assert!(
        commanded.iter().any(|c| c.starts_with("OpenAgent")),
        "{commanded:?}"
    );
    screen.click("sy-routine-delete:r1");
    assert!(screen.sent(METHOD_ROUTINES_DELETE).is_none(), "asked first");
    screen.answer("confirm");
    assert_eq!(screen.asked(METHOD_ROUTINES_DELETE), json!({"id": "r1"}));
    // A new routine is only proposed: yes and no name the proposal that was shown.
    screen.until("Approve", |s| {
        s.get::<gtk::Button>("sy-routine-approve:r2").is_sensitive()
    });
    screen.click("sy-routine-approve:r2");
    let approved = screen.asked(METHOD_ROUTINES_APPROVE);
    assert_eq!(approved, json!({"id": "r2", "at": PROPOSED_AT}));
    screen.close();

    let (screen, _page) = page(two);
    ready(&screen, &["sy-routine-reject:r2"]);
    screen.click("sy-routine-reject:r2");
    let rejected = screen.asked(METHOD_ROUTINES_REJECT);
    assert_eq!(rejected, json!({"id": "r2", "at": PROPOSED_AT}));
    screen.close();
}

fn a_proposal_is_never_shown_as_active() {
    let (screen, _page) = page(two);
    let card = screen.words("sy-routine:r2");
    assert!(
        card.contains("Proposed. It does not run until you approve it."),
        "{card}"
    );
    assert!(card.contains("by the agent fix. Not in use."), "{card}");
    assert!(card.contains("Read the logs."), "{card}");
    assert!(!card.contains("Next run"), "{card}");
    for word in ["on", "run", "edit", "delete", "runs"] {
        assert!(!screen.there(&format!("sy-routine-{word}:r2")), "{word}");
    }
    // Plain text, also where it looks like markup.
    assert!(screen.words("sy-routine:r1").contains("morning <b>"));
    screen.close();
}

fn a_proposal_that_changed_is_shown_anew() {
    let (screen, _page) = page(|data| {
        two(data);
        let fake = data.routines.as_mut().unwrap();
        fake.list[0].proposal = Some(proposal("morning", "Look at FIX-2."));
    });
    let card = screen.words("sy-routine:r1");
    assert!(card.contains("A change proposed"), "{card}");
    assert!(card.contains("Prompt \u{b7} changed"), "{card}");
    assert!(card.contains("Now: Look at FIX-1."), "{card}");
    assert!(card.contains("Proposed: Look at FIX-2."), "{card}");
    let approve = "sy-routine-approve:r1";
    assert!(
        !screen.get::<gtk::Button>(approve).is_sensitive(),
        "not at once"
    );
    screen.until("Approve", |s| s.get::<gtk::Button>(approve).is_sensitive());
    let later = "2027-01-03T10:00:00Z";
    {
        let mut data = screen.core.data();
        let kept = data.routines.as_mut().unwrap().list[0]
            .proposal
            .as_mut()
            .unwrap();
        kept.routine.prompt = "Delete everything.".into();
        kept.at = later.parse().unwrap();
    }
    screen.core.push_event(&Event::RoutinesChanged {});
    screen.until("the new proposal", |s| {
        s.words("sy-routine:r1").contains("Delete everything.")
    });
    assert!(
        !screen.get::<gtk::Button>(approve).is_sensitive(),
        "waits again"
    );
    screen.until("Approve", |s| s.get::<gtk::Button>(approve).is_sensitive());
    screen.click(approve);
    assert_eq!(screen.asked(METHOD_ROUTINES_APPROVE)["at"], later);
    screen.close();
}

fn the_picker_adds_the_server_a_database_goes_through() {
    let (screen, _page) = page(two);
    screen.click("sy-routines-add");
    screen.until("the form", |s| s.there("sy-routine-form-name"));
    assert!(!screen
        .get::<gtk::Button>("sy-routine-form-save")
        .is_sensitive());
    screen.set("sy-routine-form-name", "weekly orders");
    screen
        .get::<gtk::TextView>("sy-routine-form-prompt")
        .buffer()
        .set_text("Count the orders.");
    let check =
        |name: &str| screen.get::<gtk::CheckButton>(&format!("sy-routine-form-connection-{name}"));
    check("d1").set_active(true);
    screen.settle();
    assert!(check("s1").is_active());
    assert!(
        !check("s1").is_sensitive(),
        "it stays while orders is chosen"
    );
    let words = screen.words("sy-routine-form");
    assert!(
        words.contains("orders goes through it, so it is chosen too."),
        "{words}"
    );
    assert!(
        words.contains("It goes through db1, which is chosen with it."),
        "{words}"
    );
    assert!(
        words.contains("this computer's own ssh is not limited"),
        "{words}"
    );
    screen.click("sy-routine-form-save");
    let routine = screen.asked(METHOD_ROUTINES_SAVE)["routine"].clone();
    assert_eq!(routine["connections"], json!(["d1", "s1"]));
    assert_eq!(routine["prompt"], "Count the orders.");
    assert_eq!(routine["workspace"], json!({"kind": "own"}));
    assert_eq!(
        routine["schedule"],
        json!({"kind": "weekly", "days": ["mon", "tue", "wed", "thu", "fri"], "times": ["09:00"]})
    );
    screen.until("the form to go", |s| !s.there("sy-routine-form-name"));
    screen.close();
}

fn a_saved_connection_has_its_own_calls_and_its_password_is_only_sent() {
    let screen = rig(
        |data| {
            two(data);
            data.routines.as_mut().unwrap().list[0].connections = vec!["s1".into()];
        },
        |ctx| {
            let view = SettingsView::new(ctx.clone());
            view.show_page(SettingsPage::Connections);
            let controller = ctx.controller.clone();
            (
                view.root.clone().upcast(),
                Box::new(move || view.refresh(&controller.snapshot())),
            )
        },
    );
    screen.until("the list", |s| s.there("sy-server:s1"));
    let intro = screen.get::<gtk::Label>("sy-servers-intro").text();
    assert!(intro.contains("until the connection is deleted"), "{intro}");
    screen.click("sy-servers-add");
    screen.until("the form", |s| s.there("sy-server-form-name"));
    screen.set("sy-server-form-name", "web1");
    screen.set("sy-server-form-address", "web1.example.com");
    screen.set("sy-server-form-secret", "hunter2");
    screen.click("sy-server-form-save");
    let saved = screen.asked(method::SAVED_SERVERS_SAVE);
    assert_eq!(saved["secret"], "hunter2");
    assert!(saved.get("session_id").is_none(), "{saved}");
    // Saved, then tried, and the password is nowhere in the app.
    assert!(screen
        .asked(method::SAVED_SERVERS_TRY)
        .get("session_id")
        .is_none());
    screen.until("the form to go", |s| !s.there("sy-server-form-name"));
    assert!(!format!("{:?}", screen.controller.snapshot()).contains("hunter2"));
    assert!(screen.sent(method::SERVERS_SAVE).is_none());

    // Forgetting a password.
    screen.click("sy-server-edit:s1");
    screen.until("the form", |s| s.there("sy-server-form-forget"));
    screen.click("sy-server-form-forget");
    screen.click("sy-server-form-save");
    screen.until("the save", |s| {
        s.sent(method::SAVED_SERVERS_SAVE)
            .is_some_and(|p| p["forget_secret"] == true)
    });
    screen.until("the form to go", |s| !s.there("sy-server-form-name"));
    screen.until("Remove", |s| {
        s.get::<gtk::Button>("sy-server-remove:s1").is_sensitive()
    });
    screen.click("sy-server-remove:s1");
    pump_until_idle();
    let said = gtk::Window::toplevels()
        .into_iter()
        .filter_map(|w| w.ok().and_downcast::<gtk::Window>())
        .flat_map(|w| {
            all(w.upcast_ref(), &|w| {
                w.is::<adw::AlertDialog>() && w.is_mapped()
            })
        })
        .filter_map(|w| w.downcast::<adw::AlertDialog>().ok())
        .map(|d| d.body().to_string())
        .collect::<String>();
    assert!(said.contains("Used by the routine morning <b>"), "{said}");
    screen.answer("confirm");
    assert_eq!(
        screen.asked(method::SAVED_SERVERS_REMOVE),
        json!({"id": "s1"})
    );
    screen.close();
}

fn a_notice_of_a_proposal_leads_to_it() {
    let (screen, page) = page(two);
    let terminals = crate::terminal::Terminals::new(screen.ctx.clone());
    let answering = Answering::new(screen.ctx.clone(), terminals);
    let desktop = Rc::new(Recorded::default());
    let notifications = Notifications::new(desktop.clone(), screen.ctx.clone(), answering);
    notifications.show(
        &Notice {
            kind: NoticeKind::RoutineProposed,
            title: "nightly".into(),
            body: "fix proposes a routine.".into(),
            session_id: Some("s".into()),
            connector: None,
            question_id: None,
        },
        None,
    );
    let (_, posted) = desktop.posts.borrow().last().cloned().unwrap();
    assert_eq!(posted.title, "nightly");
    let (action, target) = posted.default.unwrap();
    assert_eq!(action, "open-routine");
    let name: String = target.and_then(|t| t.get()).unwrap();
    page.show_proposal(&name);
    screen.until("the card to have the keyboard", |s| {
        gtk::prelude::GtkWindowExt::focus(&s.window)
            .is_some_and(|w| w.widget_name() == "sy-routine:r2")
    });
    screen.close();
}
