//! The places the desktop's search opens ("Desktop search" in `docs/api.md`): at a first start from
//! the environment, in the running app through the action `open-place`. Opening only shows
//! something: nothing is started, answered or saved.

use crate::ctx::UiCommand;
use crate::window::MainWindow;
use adw::prelude::*;
use app_core::controller::Controller;
use app_core::questions::AgentAsk;
use app_core::state::AppState;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use switchyard_proto::{clean_text, Place};

pub const ACTION: &str = "open-place";
const OPEN: &str = "SWITCHYARD_OPEN";
const TEXT: &str = "SWITCHYARD_OPEN_TEXT";
const GONE: &str = "That agent is not there any more.";

/// Between two looks at what has arrived from Core.
const TICK: Duration = Duration::from_millis(150);
/// How long after a place no key press goes on.
const HELD_FOR: Duration = Duration::from_millis(500);
/// Longer than the pause before a held key starts to repeat.
const REPEAT_GAP: Duration = Duration::from_secs(1);
/// Looks for an item or the settings after the agents are there, before opening without them.
const PATIENCE: u32 = 40;
/// A place that could not be opened by then is dropped: the page does not turn much later.
pub const WAIT: Duration = Duration::from_secs(60);

thread_local! {
    /// The number of the newest place asked for. An older one that still waits gives up.
    static NEWEST: Cell<u64> = const { Cell::new(0) };
}

/// The place this process was started for. Both variables are taken out of the environment, so that
/// no terminal and no restart of the app inherits them: call it while there is only one thread.
pub fn from_env() -> Option<(Place, String)> {
    let take = |name: &str| {
        let value = std::env::var_os(name);
        std::env::remove_var(name);
        value
    };
    let (place, text) = (take(OPEN), take(TEXT));
    let text = text.map(|t| t.to_string_lossy().into_owned());
    read(place?.to_str()?, &text.unwrap_or_default())
}

/// A place and its words as a reader takes them; `None` for what is no place.
pub fn read(place: &str, text: &str) -> Option<(Place, String)> {
    Some((Place::parse(place)?, clean_text(text)))
}

/// What the window is told for a place; nothing where showing the window is all of it.
pub fn command(place: &Place, text: &str) -> Vec<UiCommand> {
    match place {
        Place::Agent(id) => vec![UiCommand::OpenAgent(id.clone(), None)],
        Place::Ask(id) => vec![UiCommand::AskFromSearch(id.clone())],
        Place::Item(id) => vec![UiCommand::OpenItem(id.clone())],
        Place::New => vec![UiCommand::NewAgentWith(text.to_string())],
        Place::Questions => vec![UiCommand::OpenQuestions],
        Place::Show => vec![],
    }
}

/// The parameter of the action.
pub fn parameter(place: &Place, text: &str) -> glib::Variant {
    (place.to_string(), text).to_variant()
}

/// The activation token this process was started with. A constructor of GTK takes it out of the
/// environment before `main`, so it is read from what the kernel kept of the start.
pub fn activation_token() -> Option<String> {
    let started_with = std::fs::read("/proc/self/environ").ok()?;
    let value = started_with
        .split(|byte| *byte == 0)
        .find_map(|one| one.strip_prefix(b"XDG_ACTIVATION_TOKEN="))?;
    String::from_utf8(value.to_vec()).ok()
}

/// What a second start says to the running app: `org.gtk.Actions.Activate` for `open-place`, with
/// the `token` that lets the window come to the front. GTK 4.14 sends none for a second start, so
/// the call is made here and not by `GApplication`.
pub fn hand_over(place: &Place, text: &str, token: Option<String>) -> glib::Variant {
    (ACTION, vec![parameter(place, text)], platform_data(token)).to_variant()
}

/// `org.gtk.Application.Activate`, with the same token.
fn activate(token: Option<String>) -> glib::Variant {
    (platform_data(token),).to_variant()
}

fn platform_data(token: Option<String>) -> HashMap<String, glib::Variant> {
    let mut data: HashMap<String, glib::Variant> = HashMap::new();
    if let Some(token) = token.filter(|t| !t.is_empty()) {
        for key in ["activation-token", "desktop-startup-id"] {
            data.insert(key.into(), token.to_variant());
        }
    }
    data
}

/// Hands the place to the app that already runs; `None` when this process is the first.
pub fn to_running(app: &adw::Application, place: &Place, text: &str) -> Option<glib::ExitCode> {
    if app.register(gio::Cancellable::NONE).is_err() || !app.is_remote() {
        return None;
    }
    // An app from before `open-place` is still brought up.
    let (interface, call) = if app.has_action(ACTION) {
        let call = hand_over(place, text, activation_token());
        ("org.gtk.Actions", call)
    } else {
        ("org.gtk.Application", activate(activation_token()))
    };
    let sent = app
        .dbus_connection()
        .zip(app.dbus_object_path())
        .zip(app.application_id())
        .map(|((bus, path), id)| {
            bus.call_sync(
                Some(&id),
                &path,
                interface,
                "Activate",
                Some(&call),
                None,
                gio::DBusCallFlags::NONE,
                -1,
                gio::Cancellable::NONE,
            )
        });
    // GLib warns about a registered application that ends without `run`.
    std::mem::forget(app.clone());
    Some(match sent {
        Some(Ok(_)) => glib::ExitCode::SUCCESS,
        // The error names the bus, never the words.
        _ => {
            eprintln!("Could not reach the running Switchyard.");
            glib::ExitCode::FAILURE
        }
    })
}

/// `open-place` with `(ss)`. Anyone on the session bus can send it, so it is read as the
/// environment is, and what is no place only shows the window.
pub fn action(run: impl Fn(Place, String) + 'static) -> gio::SimpleAction {
    let action =
        gio::SimpleAction::new(ACTION, Some(glib::VariantTy::new("(ss)").expect("a type")));
    action.connect_activate(move |_, parameter| {
        if let Some((place, text)) = parameter.and_then(|p| p.get::<(String, String)>()) {
            let (place, text) = read(&place, &text).unwrap_or((Place::Show, String::new()));
            run(place, text);
        }
    });
    action
}

/// Whether what the place shows has arrived from Core.
fn arrived(state: &AppState, place: &Place) -> bool {
    match place {
        Place::Item(id) => state.inbox.iter().any(|item| &item.id == id),
        Place::New => state.settings.is_some(),
        _ => true,
    }
}

/// Shows the window and, once Core has said what there is, the place in it. At a `first_start` this
/// also picks the page the app starts with, unless the place is a page of its own. A place still
/// waiting is dropped by a newer one, by closing the window and after [`WAIT`].
pub fn open(
    win: &Rc<MainWindow>,
    controller: &Controller,
    place: Place,
    text: String,
    first_start: bool,
) {
    open_within(win, controller, place, text, first_start, WAIT);
}

/// [`open`] with another limit on the waiting.
pub fn open_within(
    win: &Rc<MainWindow>,
    controller: &Controller,
    place: Place,
    text: String,
    first_start: bool,
    wait: Duration,
) {
    let number = NEWEST.get() + 1;
    NEWEST.set(number);
    win.present();
    if place == Place::Show {
        if first_start {
            win.start_selection(None);
        }
        return;
    }
    let (win, controller) = (Rc::downgrade(win), controller.clone());
    let (asked, mut waited) = (Instant::now(), 0);
    let mut look = move || {
        let Some(win) = win.upgrade().filter(|w| w.window.is_visible()) else {
            return glib::ControlFlow::Break;
        };
        if NEWEST.get() != number || asked.elapsed() >= wait {
            return glib::ControlFlow::Break;
        }
        let state = controller.snapshot();
        // Without Core there is nothing to open yet; the words are kept until there is.
        if !state.is_connected() || !state.loaded_once {
            return glib::ControlFlow::Continue;
        }
        if !arrived(&state, &place) && waited < PATIENCE {
            waited += 1;
            return glib::ControlFlow::Continue;
        }
        let gone = matches!(&place, Place::Agent(id) | Place::Ask(id)
            if !state.agents.contains_key(id));
        // The form and the sentence lie over the page the app would have started with anyway.
        if first_start && (gone || place == Place::New) {
            win.start_selection(None);
        }
        if gone {
            say(&win, GONE);
        } else {
            if matches!(place, Place::Agent(_) | Place::Ask(_)) {
                drop_held_keys(&win);
            }
            match &place {
                // Its terminal shows the same question, so it gets the guarded one.
                Place::Agent(id) if waits(&state, id) => {
                    win.command(UiCommand::AskFromSearch(id.clone()))
                }
                _ => {
                    for command in command(&place, &text) {
                        win.command(command);
                    }
                }
            }
        }
        glib::ControlFlow::Break
    };
    if look() == glib::ControlFlow::Continue {
        glib::timeout_add_local(TICK, look);
    }
}

/// Whether the agent asks something that the app can answer.
fn waits(state: &AppState, id: &str) -> bool {
    state.answers_supported && state.agents.get(id).and_then(AgentAsk::of).is_some()
}

/// The name of the controller that [`drop_held_keys`] puts on the window.
const GUARD: &str = "sy-place-guard";

/// The Return that chose the place may still be held, and would reach the terminal of the agent.
/// For [`HELD_FOR`] no press goes on, and a key dropped then stays dropped while its repeats come.
fn drop_held_keys(win: &MainWindow) {
    let controllers = win.window.observe_controllers();
    let old: Vec<gtk::EventController> = (0..controllers.n_items())
        .filter_map(|i| controllers.item(i).and_downcast())
        .filter(|c: &gtk::EventController| c.name().as_deref() == Some(GUARD))
        .collect();
    for guard in old {
        win.window.remove_controller(&guard);
    }
    let keys = gtk::EventControllerKey::new();
    keys.set_name(Some(GUARD));
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let held: Rc<RefCell<HashMap<gtk::gdk::Key, Instant>>> = Rc::default();
    let until = Instant::now() + HELD_FOR;
    let dropped = held.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        let now = Instant::now();
        let mut held = dropped.borrow_mut();
        // A release that went elsewhere must not eat the next press for ever.
        let repeated = held
            .get(&key)
            .is_some_and(|last| now.duration_since(*last) < REPEAT_GAP);
        if now < until || repeated {
            held.insert(key, now);
            return glib::Propagation::Stop;
        }
        held.remove(&key);
        glib::Propagation::Proceed
    });
    keys.connect_key_released(move |_, key, _, _| {
        held.borrow_mut().remove(&key);
    });
    win.window.add_controller(keys);
}

/// A toast in the main window, whose content is the toast overlay.
fn say(win: &MainWindow, words: &str) {
    if let Some(toasts) = win.window.content().and_downcast::<adw::ToastOverlay>() {
        let toast = adw::Toast::new(words);
        toast.set_use_markup(false);
        toasts.add_toast(toast);
    }
}
