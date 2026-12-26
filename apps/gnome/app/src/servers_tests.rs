//! The "Servers" panel and its form in a real window against the fake Core. Called from the one
//! test that owns GTK (`runterm::tests`).

use crate::panel_tests::{all, named, Page};
use crate::runterm::tests::{pump_until, pump_until_idle};
use adw::prelude::*;
use app_core::panel::Panel;
use app_core::testing::{
    changed_key_server, enable_servers, server, FakeData, Tried, FINGERPRINT, OTHER_FINGERPRINT,
};
use serde_json::{json, Value};
use std::time::Duration;
use switchyard_proto::{method, SessionState};

pub fn the_servers_panel() {
    an_older_core_has_no_entry();
    the_list_shows_each_server_and_its_buttons();
    a_new_and_a_changed_key_are_accepted_as_shown();
    the_form_sends_what_it_shows_and_then_tries();
    a_refusal_stays_beside_its_field();
    a_saved_password_is_replaced_or_forgotten();
    on_a_host_the_key_file_is_typed();
    a_try_is_waited_for_and_remove_asks_once();
    open_runs_what_core_answers();
    what_open_starts_stays_when_the_app_goes();
    a_password_and_a_late_answer_do_not_outlive_their_form();
    what_is_not_offered_and_an_update_for_a_host();
    a_passphrase_does_not_become_a_password();
    a_save_that_answers_late_changes_nothing_else();
    a_key_that_arrives_during_the_question_is_not_accepted();
    nothing_to_use_and_a_finished_agent();
    twenty_long_names_fit_a_narrow_panel();
}

fn with(width: i32, edit: impl FnOnce(&mut FakeData)) -> Page {
    Page::new(width, |data| {
        enable_servers(data);
        edit(data);
    })
}

/// The page with the panel open and its list drawn.
fn open(width: i32, edit: impl FnOnce(&mut FakeData)) -> Page {
    let page = with(width, edit);
    pump_until("the entry", || {
        page.view.refresh(&page.controller.snapshot());
        named(&page.root(), "sy-panel-servers").is_visible()
    });
    page.click("sy-panel-servers");
    until(&page, "the list", |p| {
        let state = p.controller.snapshot();
        state.servers.list(&p.id).is_some()
    });
    page
}

/// Draws what Core said, as the window does on every change.
fn until(page: &Page, what: &str, mut done: impl FnMut(&Page) -> bool) {
    pump_until(what, || {
        page.view.refresh(&page.controller.snapshot());
        done(page)
    });
    pump_until_idle();
    page.view.refresh(&page.controller.snapshot());
    pump_until_idle();
}

/// The page's window and its dialogs, which open as windows of their own here. Not those that an
/// earlier test left open.
fn windows(page: &Page) -> Vec<gtk::Window> {
    let of_the_page = |window: &gtk::Window| {
        std::iter::successors(Some(window.clone()), |w| w.transient_for()).any(|w| w == page.window)
    };
    let windows = gtk::Window::toplevels();
    (0..windows.n_items())
        .filter_map(|at| windows.item(at).and_downcast::<gtk::Window>())
        .filter(|window| window.is_mapped() && of_the_page(window))
        .collect()
}

/// The widgets on screen, in the page's window and in its dialogs.
fn on_screen(page: &Page, wanted: &dyn Fn(&gtk::Widget) -> bool) -> Vec<gtk::Widget> {
    windows(page)
        .into_iter()
        .flat_map(|window| all(window.upcast_ref(), &|w| w.is_mapped() && wanted(w)))
        .collect()
}

fn mapped(page: &Page, name: &str) -> Vec<gtk::Widget> {
    on_screen(page, &|w| w.widget_name() == name)
}

fn there(page: &Page, name: &str) -> bool {
    !mapped(page, name).is_empty()
}

fn get<T: IsA<gtk::Widget>>(page: &Page, name: &str) -> T {
    // The newest window's: a dialog that was closed may still be fading in this display.
    mapped(page, name)
        .into_iter()
        .last()
        .unwrap_or_else(|| panic!("{name} is not on screen"))
        .downcast()
        .unwrap_or_else(|_| panic!("{name} is something else"))
}

fn words(widget: &gtk::Widget) -> Vec<String> {
    all(widget, &|w| w.is::<gtk::Label>() && w.is_mapped())
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Label>().ok())
        .map(|l| l.text().to_string())
        .collect()
}

fn row(page: &Page, id: &str) -> String {
    words(&get::<gtk::Widget>(page, &format!("sy-server:{id}"))).join("\n")
}

fn click(page: &Page, name: &str) {
    get::<gtk::Button>(page, name).emit_clicked();
    pump_until_idle();
}

fn set(page: &Page, name: &str, text: &str) {
    get::<gtk::Widget>(page, name)
        .dynamic_cast::<gtk::Editable>()
        .expect("a field")
        .set_text(text);
}

fn text_of(page: &Page, name: &str) -> String {
    let widget = get::<gtk::Widget>(page, name);
    match widget.downcast_ref::<gtk::Label>() {
        Some(label) => label.text().to_string(),
        None => widget
            .dynamic_cast::<gtk::Editable>()
            .expect("a label or a field")
            .text()
            .to_string(),
    }
}

fn choose(page: &Page, name: &str) {
    get::<gtk::ToggleButton>(page, name).set_active(true);
    pump_until_idle();
}

fn sent(page: &Page, method: &str) -> Option<Value> {
    page._core.last_params(method)
}

fn called(page: &Page, method: &str) -> usize {
    let called = page._core.methods_called();
    called.iter().filter(|m| *m == method).count()
}

fn sensitive(page: &Page, name: &str) -> bool {
    get::<gtk::Widget>(page, name).is_sensitive()
}

fn question(page: &Page) -> adw::AlertDialog {
    let asked = || on_screen(page, &|w| w.is::<adw::AlertDialog>());
    pump_until("the question", || !asked().is_empty());
    asked().remove(0).downcast().unwrap()
}

fn answer(dialog: &adw::AlertDialog, response: &str) {
    dialog.emit_by_name::<()>("response", &[&response]);
    dialog.force_close();
    pump_until_idle();
}

/// Every case ends here: a dialog it opened must be gone by itself, not with the window.
#[track_caller]
fn close(page: Page) {
    pump_until_idle();
    let left: Vec<_> = windows(&page)
        .iter()
        .filter(|w| **w != page.window)
        .map(|w| words(w.upcast_ref()))
        .collect();
    assert!(left.is_empty(), "still open: {left:?}");
    page.close();
}

fn an_older_core_has_no_entry() {
    let page = Page::new(1000, |_| {});
    let button = named(&page.root(), "sy-panel-servers");
    assert!(!button.is_visible());
    close(page);
    let page = open(1000, |_| {});
    let strip = named(&page.root(), "sy-panel-strip");
    let names: Vec<String> = all(&strip, &|w| w.is::<gtk::ToggleButton>() && w.is_visible())
        .iter()
        .map(|w| w.widget_name().to_string())
        .collect();
    let at = |name: &str| names.iter().position(|n| n == name);
    assert!(at("sy-panel-servers").is_some(), "{names:?}");
    // After "Environment", which this Core does not have.
    assert_eq!(Panel::ALL[8], Panel::Servers);
    assert_eq!(Panel::ALL[7], Panel::Environment);
    close(page);
}

fn the_list_shows_each_server_and_its_buttons() {
    let page = open(1000, |data| {
        let fake = data.servers.as_mut().unwrap();
        let list = fake.lists.get_mut(&data.sessions[0].id).unwrap();
        list.servers
            .push(server("s5", "shell", "winrm", "2001:db8::17"));
        list.rdp_program = None;
    });
    let intro = text_of(&page, "sy-servers-intro");
    assert_eq!(intro, "This agent reaches them by name: yard connect NAME");
    // The tag stands right after the name in every row, and the state at the right edge.
    for id in ["s1", "s2", "s3"] {
        let row: gtk::Widget = get(&page, &format!("sy-server:{id}"));
        let of = |name: &str| named(&row, name).compute_bounds(&row).unwrap();
        let (name, tag, state) = (
            of("sy-server-name"),
            of("sy-server-protocol"),
            of("sy-server-state"),
        );
        // Measured from the words, not from the room the label was given.
        let said: gtk::Label = named(&row, "sy-server-name").downcast().unwrap();
        let gap = tag.x() - (name.x() + said.layout().pixel_size().0 as f32);
        assert!((gap - 8.0).abs() < 1.0, "{id}: {gap} between name and tag");
        let right = row.width() as f32 - (state.x() + state.width());
        assert!(right < 20.0, "{id}: {right} right of the state");
    }
    let db = row(&page, "s1");
    for said in ["db1", "SSH", "deploy@db1.example", "Ready \u{b7} "] {
        assert!(db.contains(said), "{said}: {db}");
    }
    assert!(row(&page, "s2").contains("192.0.2.17, port 2222"));
    assert!(row(&page, "s4").contains("The server refused the password."));
    for id in ["s1", "s4"] {
        assert!(there(&page, &format!("sy-server-try:{id}")));
        assert!(!there(&page, &format!("sy-server-open:{id}")), "SSH: {id}");
    }
    // Without an RDP program the row says so before the owner clicks.
    assert!(row(&page, "s3").contains("No RDP program was found. Install FreeRDP."));
    assert!(row(&page, "s3").contains("sudo apt install freerdp3-x11"));
    let open_it: gtk::Button = get(&page, "sy-server-open:s3");
    assert!(!open_it.is_sensitive());
    // A protocol of a newer version: its word, and nothing to try or open.
    let other = row(&page, "s5");
    assert!(
        other.contains("winrm") && other.contains("2001:db8::17"),
        "{other}"
    );
    assert!(!there(&page, "sy-server-try:s5") && !there(&page, "sy-server-open:s5"));
    assert!(there(&page, "sy-server-edit:s5") && there(&page, "sy-server-remove:s5"));
    close(page);
}

fn a_new_and_a_changed_key_are_accepted_as_shown() {
    let page = open(1000, |data| {
        let fake = data.servers.as_mut().unwrap();
        let list = fake.lists.get_mut(&data.sessions[0].id).unwrap();
        list.servers.push(changed_key_server());
    });
    let row_of_build: gtk::Widget = get(&page, "sy-server:s2");
    let print: gtk::Label = named(&row_of_build, "sy-server-print").downcast().unwrap();
    assert_eq!(print.text(), FINGERPRINT.to_string());
    assert!(print.is_selectable());
    assert!(row(&page, "s2").contains("Compare it with the key on the server, then accept it."));
    let changed = row(&page, "s9");
    for said in [
        "Accepted before \u{b7} ED25519".to_string(),
        "The server shows now \u{b7} RSA".to_string(),
    ] {
        assert!(changed.contains(&said), "{said}: {changed}");
    }
    assert!(changed.contains("Key changed"), "{changed}");
    assert!(
        changed.contains("The server's key has changed."),
        "{changed}"
    );
    let accept: gtk::Button = get(&page, "sy-server-accept:s9");
    assert_eq!(accept.label().unwrap(), "Accept the new key");
    let accept: gtk::Button = get(&page, "sy-server-accept:s2");
    assert_eq!(accept.label().unwrap(), "Accept key");
    until(&page, "the button", |p| sensitive(p, "sy-server-accept:s2"));
    // Another key arrives: the button waits again, and what is not drawn yet is not sent.
    {
        let mut data = page._core.data();
        let list = data
            .servers
            .as_mut()
            .unwrap()
            .lists
            .get_mut(&page.id)
            .unwrap();
        list.servers[1]
            .host_key
            .offered
            .as_mut()
            .unwrap()
            .fingerprint = "SHA256:other".into();
    }
    page.controller.load_servers();
    until(&page, "the other key", |p| {
        row(p, "s2").contains("SHA256:other")
    });
    assert!(!sensitive(&page, "sy-server-accept:s2"));
    click(&page, "sy-server-accept:s2");
    assert_eq!(called(&page, method::SERVERS_ACCEPT_KEY), 0);
    until(&page, "the button", |p| sensitive(p, "sy-server-accept:s2"));
    click(&page, "sy-server-accept:s2");
    until(&page, "the accepted key", |p| {
        !there(p, "sy-server-accept:s2")
    });
    assert_eq!(
        sent(&page, method::SERVERS_ACCEPT_KEY).unwrap(),
        json!({"session_id": page.id, "id": "s2", "fingerprint": "SHA256:other"})
    );
    until(&page, "the button", |p| sensitive(p, "sy-server-accept:s9"));
    click(&page, "sy-server-accept:s9");
    let asked = question(&page);
    assert_eq!(asked.heading().unwrap(), "Accept the new key?");
    let body = words(asked.upcast_ref()).join("\n");
    assert!(
        body.contains(FINGERPRINT) && body.contains(OTHER_FINGERPRINT),
        "{body}"
    );
    assert_eq!(called(&page, method::SERVERS_ACCEPT_KEY), 1, "asked first");
    answer(&asked, "confirm");
    until(&page, "the accepted new key", |p| {
        !there(p, "sy-server-accept:s9")
    });
    let params = sent(&page, method::SERVERS_ACCEPT_KEY).unwrap();
    assert_eq!(params["fingerprint"], OTHER_FINGERPRINT);
    close(page);
}

fn the_form_sends_what_it_shows_and_then_tries() {
    let page = open(1000, |_| {});
    click(&page, "sy-servers-add");
    assert!(there(&page, "sy-server-form-secret"));
    assert!(!there(&page, "sy-server-form-key_file"));
    assert_eq!(
        text_of(&page, "sy-server-form-secret-help"),
        "Kept in your keyring. The agent is not shown it."
    );
    choose(&page, "sy-server-form-auth-key_file");
    assert!(there(&page, "sy-server-form-key_file") && there(&page, "sy-server-form-choose"));
    assert_eq!(text_of(&page, "sy-server-form-secret-title"), "Passphrase");
    choose(&page, "sy-server-form-auth-own");
    assert!(!there(&page, "sy-server-form-key_file") && !there(&page, "sy-server-form-secret"));
    // RDP has two ways and its own port.
    let protocol: gtk::DropDown = get(&page, "sy-server-form-protocol");
    protocol.set_selected(1);
    pump_until_idle();
    assert_eq!(text_of(&page, "sy-server-form-port-help"), "Empty: 3389");
    assert!(!there(&page, "sy-server-form-auth-key_file"));
    let own: gtk::ToggleButton = get(&page, "sy-server-form-auth-own");
    assert_eq!(own.label().unwrap(), "The RDP program asks");
    protocol.set_selected(0);
    choose(&page, "sy-server-form-auth-password");
    set(&page, "sy-server-form-name", "web");
    set(&page, "sy-server-form-address", "web.example");
    set(&page, "sy-server-form-secret", "correct horse");
    let secret: gtk::Widget = get(&page, "sy-server-form-secret");
    click(&page, "sy-server-form-save");
    until(&page, "the try", |p| {
        called(p, method::SERVERS_TRY) == 1 && there(p, "sy-server:n1")
    });
    assert_eq!(
        sent(&page, method::SERVERS_SAVE).unwrap(),
        json!({"session_id": page.id, "secret": "correct horse", "server": {"name": "web",
            "protocol": "ssh", "address": "web.example", "auth": "password"}})
    );
    assert_eq!(
        sent(&page, method::SERVERS_TRY).unwrap(),
        json!({"session_id": page.id, "id": "n1"})
    );
    assert!(!there(&page, "sy-server-form-save"), "the form went");
    let field = secret.dynamic_cast::<gtk::Editable>().unwrap();
    assert_eq!(field.text(), "", "the password does not stay in the app");
    // It is nowhere on screen or in a tooltip.
    let kept = on_screen(&page, &|w| {
        w.tooltip_text().is_some_and(|t| t.contains("horse"))
            || w.downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.text().contains("horse"))
    });
    assert!(kept.is_empty());
    until(&page, "ready", |p| row(p, "n1").contains("Ready"));
    close(page);
}

fn a_refusal_stays_beside_its_field() {
    let page = open(1000, |_| {});
    click(&page, "sy-servers-add");
    set(&page, "sy-server-form-name", "DB1");
    set(&page, "sy-server-form-address", "db1.example");
    set(&page, "sy-server-form-port", "99999");
    click(&page, "sy-server-form-save");
    assert_eq!(
        text_of(&page, "sy-server-form-error-port"),
        "The port is 1 to 65535."
    );
    assert_eq!(called(&page, method::SERVERS_SAVE), 0);
    set(&page, "sy-server-form-port", "");
    click(&page, "sy-server-form-save");
    pump_until("the refusal", || there(&page, "sy-server-form-error-name"));
    assert_eq!(
        text_of(&page, "sy-server-form-error-name"),
        "This agent already has a server named db1."
    );
    assert!(!there(&page, "sy-server-form-error-port"));
    assert!(there(&page, "sy-server-form-save"), "nothing closes");
    // Without a field: above the buttons.
    page._core.data().servers.as_mut().unwrap().refuse_save =
        Some((None, -32005, "This agent has 20 servers.".into()));
    click(&page, "sy-server-form-save");
    pump_until("the refusal", || there(&page, "sy-server-form-error"));
    assert_eq!(
        text_of(&page, "sy-server-form-error"),
        "This agent has 20 servers."
    );
    assert!(!there(&page, "sy-server-form-error-name"));
    assert_eq!(called(&page, method::SERVERS_TRY), 0);
    click(&page, "sy-server-form-cancel");
    pump_until("the form to go", || !there(&page, "sy-server-form-save"));
    close(page);
}

fn a_saved_password_is_replaced_or_forgotten() {
    let page = open(1000, |_| {});
    click(&page, "sy-server-edit:s1");
    assert_eq!(text_of(&page, "sy-server-form-name"), "db1");
    assert_eq!(text_of(&page, "sy-server-form-saved"), "Saved");
    assert!(!there(&page, "sy-server-form-secret"));
    click(&page, "sy-server-form-replace");
    assert_eq!(
        text_of(&page, "sy-server-form-secret"),
        "",
        "never read back"
    );
    assert_eq!(
        text_of(&page, "sy-server-form-secret-help"),
        "Left empty, the saved password stays."
    );
    click(&page, "sy-server-form-keep");
    click(&page, "sy-server-form-forget");
    assert_eq!(
        text_of(&page, "sy-server-form-saved"),
        "Forgotten when you save."
    );
    click(&page, "sy-server-form-save");
    pump_until("the save", || called(&page, method::SERVERS_SAVE) == 1);
    let params = sent(&page, method::SERVERS_SAVE).unwrap();
    assert_eq!(params["forget_secret"], true);
    assert_eq!(params["server"]["id"], "s1");
    assert!(params.get("secret").is_none());
    close(page);
}

fn a_password_and_a_late_answer_do_not_outlive_their_form() {
    let page = open(1000, |data| {
        data.method_delays
            .insert(method::SERVERS_SAVE.into(), Duration::from_millis(500));
        let fake = data.servers.as_mut().unwrap();
        fake.refuse_save = Some((Some("name"), -32005, "Taken.".into()));
    });
    let typed = |page: &Page| {
        set(page, "sy-server-form-name", "web");
        set(page, "sy-server-form-address", "web.example");
        set(page, "sy-server-form-secret", "correct horse");
        get::<gtk::Widget>(page, "sy-server-form-secret")
    };
    let text = |field: &gtk::Widget| {
        let field = field.clone().dynamic_cast::<gtk::Editable>().unwrap();
        field.text().to_string()
    };
    // Cancel clears, and "Undo" does not bring it back.
    click(&page, "sy-servers-add");
    let field = typed(&page);
    click(&page, "sy-server-form-cancel");
    assert_eq!(text(&field), "");
    let inner = field
        .clone()
        .dynamic_cast::<gtk::Editable>()
        .unwrap()
        .delegate()
        .unwrap()
        .dynamic_cast::<gtk::Widget>()
        .unwrap();
    let _ = inner.activate_action("text.undo", None);
    assert_eq!(text(&field), "");
    // The refusal of a form that was closed does not reach the next one.
    click(&page, "sy-servers-add");
    typed(&page);
    click(&page, "sy-server-form-save");
    click(&page, "sy-server-form-cancel");
    click(&page, "sy-servers-add");
    let started = std::time::Instant::now();
    pump_until("the late answer", || {
        started.elapsed() > Duration::from_millis(900)
    });
    assert!(!there(&page, "sy-server-form-error-name"));
    assert!(there(&page, "sy-server-form-save"));
    // Another agent: the form and its password go.
    let field = typed(&page);
    let other = page.controller.snapshot();
    let other = other
        .agents
        .keys()
        .find(|id| **id != page.id)
        .unwrap()
        .clone();
    page.view.select(&other, None, &page.controller.snapshot());
    // (A closed dialog of this display may still be fading; this field's one must be gone.)
    pump_until("the form to go", || !field.is_mapped());
    assert_eq!(text(&field), "");
    close(page);
}

fn what_is_not_offered_and_an_update_for_a_host() {
    let note = "Update Switchyard on old-box to use servers.";
    let page = open(1000, |data| {
        data.sessions[0].host = "old-box".into();
        data.hosts.push(switchyard_proto::Host {
            name: "old-box".into(),
            ssh_target: "old-box".into(),
            daemon_version: Some("0.1.0".into()),
            status: switchyard_proto::HostStatus::Connected,
            update_command: None,
            claude_path: None,
            codex_path: None,
            opencode_path: None,
        });
        let fake = data.servers.as_mut().unwrap();
        let list = fake.lists.get_mut(&data.sessions[0].id).unwrap();
        list.usable = false;
        list.update_command = Some("yard host add old-box".into());
        list.note = Some(note.into());
        list.protocols = vec!["ssh".into(), "winrm".into()];
    });
    until(&page, "the command", |p| there(p, "sy-servers-update"));
    assert_eq!(text_of(&page, "sy-servers-update"), "yard host add old-box");
    assert!(there(&page, "sy-servers-copy"));
    click(&page, "sy-servers-add");
    let protocol: gtk::DropDown = get(&page, "sy-server-form-protocol");
    assert_eq!(protocol.model().unwrap().n_items(), 1, "SSH alone");
    assert_eq!(
        get::<gtk::Button>(&page, "sy-server-form-save")
            .label()
            .unwrap(),
        "Save"
    );
    click(&page, "sy-server-form-cancel");
    close(page);
}

fn a_passphrase_does_not_become_a_password() {
    let page = open(1000, |_| {});
    click(&page, "sy-servers-add");
    choose(&page, "sy-server-form-auth-key_file");
    set(&page, "sy-server-form-secret", "correct horse");
    get::<gtk::DropDown>(&page, "sy-server-form-protocol").set_selected(1);
    pump_until_idle();
    assert_eq!(text_of(&page, "sy-server-form-secret"), "");
    click(&page, "sy-server-form-cancel");
    close(page);
}

/// A save that Core is slow to take: its form is cancelled, or another agent is looked at.
fn a_save_that_answers_late_changes_nothing_else() {
    let page = open(1000, |data| {
        data.method_delays
            .insert(method::SERVERS_SAVE.into(), Duration::from_millis(500));
    });
    let wait = || {
        let started = std::time::Instant::now();
        pump_until("the late answer", || {
            started.elapsed() > Duration::from_millis(900)
        });
    };
    // The server is held while it is saved.
    click(&page, "sy-server-edit:s1");
    click(&page, "sy-server-form-save");
    click(&page, "sy-server-form-cancel");
    until(&page, "the held row", |p| !sensitive(p, "sy-server-try:s1"));
    wait();
    assert!(sensitive(&page, "sy-server-try:s1"));
    assert_eq!(
        called(&page, method::SERVERS_TRY),
        0,
        "cancelled: not tried"
    );
    click(&page, "sy-server-edit:s1");
    click(&page, "sy-server-form-save");
    let other = page.controller.snapshot();
    let other = other
        .agents
        .keys()
        .find(|id| **id != page.id)
        .unwrap()
        .clone();
    page.view.select(&other, None, &page.controller.snapshot());
    wait();
    assert_eq!(
        called(&page, method::SERVERS_TRY),
        0,
        "another agent: not tried"
    );
    assert!(page.said().is_empty());
    close(page);
}

fn a_key_that_arrives_during_the_question_is_not_accepted() {
    let page = open(1000, |data| {
        let fake = data.servers.as_mut().unwrap();
        let list = fake.lists.get_mut(&data.sessions[0].id).unwrap();
        list.servers.push(changed_key_server());
    });
    until(&page, "the button", |p| sensitive(p, "sy-server-accept:s9"));
    click(&page, "sy-server-accept:s9");
    let asked = question(&page);
    {
        let mut data = page._core.data();
        let list = data
            .servers
            .as_mut()
            .unwrap()
            .lists
            .get_mut(&page.id)
            .unwrap();
        let s9 = list.servers.iter_mut().find(|s| s.id == "s9").unwrap();
        s9.host_key.offered.as_mut().unwrap().fingerprint = "SHA256:later".into();
    }
    page.controller.load_servers();
    until(&page, "the later key", |p| {
        row(p, "s9").contains("SHA256:later")
    });
    answer(&asked, "confirm");
    pump_until("the call", || {
        called(&page, method::SERVERS_ACCEPT_KEY) == 1
    });
    assert_eq!(
        sent(&page, method::SERVERS_ACCEPT_KEY).unwrap()["fingerprint"],
        OTHER_FINGERPRINT,
        "what the question showed"
    );
    close(page);
}

fn on_a_host_the_key_file_is_typed() {
    let page = open(1000, |data| {
        data.sessions[0].host = "build-box".into();
        let fake = data.servers.as_mut().unwrap();
        let list = fake.lists.get_mut(&data.sessions[0].id).unwrap();
        list.computer = "build-box".into();
    });
    click(&page, "sy-server-edit:s2");
    assert_eq!(
        text_of(&page, "sy-server-form-key_file"),
        "~/.ssh/id_deploy"
    );
    assert!(!there(&page, "sy-server-form-choose"));
    assert_eq!(
        text_of(&page, "sy-server-form-there"),
        "The file is on build-box, where this agent runs."
    );
    click(&page, "sy-server-form-cancel");
    close(page);
}

fn a_try_is_waited_for_and_remove_asks_once() {
    let page = open(1000, |data| {
        data.method_delays
            .insert(method::SERVERS_TRY.into(), Duration::from_millis(600));
        data.servers.as_mut().unwrap().tries.insert(
            "s1".into(),
            Tried {
                state: "unreachable",
                problem: Some(("unreachable", "Could not reach db1.example.")),
                offered: None,
            },
        );
    });
    click(&page, "sy-server-try:s1");
    until(&page, "Trying", |p| row(p, "s1").contains("Trying\u{2026}"));
    for button in ["try", "edit", "remove"] {
        let button: gtk::Button = get(&page, &format!("sy-server-{button}:s1"));
        assert!(!button.is_sensitive(), "{}", button.widget_name());
    }
    assert!(get::<gtk::Button>(&page, "sy-server-try:s4").is_sensitive());
    until(&page, "the result", |p| {
        row(p, "s1").contains("Could not reach db1.example.")
    });
    assert!(get::<gtk::Button>(&page, "sy-server-try:s1").is_sensitive());

    click(&page, "sy-server-remove:s1");
    let dialog = question(&page);
    assert_eq!(dialog.heading().unwrap(), "Remove server");
    assert_eq!(dialog.body(), "Remove db1? Its password is deleted.");
    assert_eq!(called(&page, method::SERVERS_REMOVE), 0);
    answer(&dialog, "confirm");
    until(&page, "it to go", |p| !there(p, "sy-server:s1"));
    assert_eq!(
        sent(&page, method::SERVERS_REMOVE).unwrap(),
        json!({"session_id": page.id, "id": "s1"})
    );
    close(page);
}

fn open_runs_what_core_answers() {
    let page = open(1000, |data| {
        data.servers.as_mut().unwrap().open = [
            "/bin/sh",
            "-c",
            "echo 'The certificate is not the accepted one.' >&2; exit 1",
        ]
        .map(String::from)
        .to_vec();
    });
    click(&page, "sy-server-open:s3");
    click(&page, "sy-server-open:s3");
    pump_until("the line", || {
        page.said() == ["The certificate is not the accepted one."]
    });
    assert_eq!(
        sent(&page, method::SERVERS_OPEN).unwrap(),
        json!({"session_id": page.id, "id": "s3"})
    );
    // Two clicks ask once, and the button waits after the program started.
    assert_eq!(called(&page, method::SERVERS_OPEN), 1);
    until(&page, "the held button", |p| {
        !sensitive(p, "sy-server-open:s3")
    });
    let held: gtk::Button = get(&page, "sy-server-open:s3");
    assert_eq!(held.label().unwrap(), "Opening\u{2026}");
    let started = std::time::Instant::now();
    until(&page, "the button again", |p| {
        sensitive(p, "sy-server-open:s3")
    });
    assert!(started.elapsed() > Duration::from_secs(1));
    close(page);
}

/// The program is not tied to the app: no shell between, a process group of its own, and no pipe.
fn what_open_starts_stays_when_the_app_goes() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let script = "{ cut -d' ' -f5 /proc/$$/stat; echo $$; readlink /proc/$$/fd/2; \
        printf '%s\n' \"$1\"; } > \"$2.part\"; mv \"$2.part\" \"$2\"";
    let argv = [
        "/bin/sh",
        "-c",
        script,
        "sh",
        "$HOME; false",
        out.to_str().unwrap(),
    ]
    .map(String::from);
    crate::servers_tab::run_apart(&argv, |line| panic!("{line}")).unwrap();
    pump_until("the program", || out.exists());
    let said = std::fs::read_to_string(&out).unwrap();
    let said: Vec<&str> = said.lines().collect();
    assert_eq!(said[0], said[1], "it leads its own process group");
    assert!(
        said[2].ends_with("(deleted)"),
        "stderr is a file: {}",
        said[2]
    );
    assert_eq!(
        said[3], "$HOME; false",
        "an argument is not read by a shell"
    );
    assert!(crate::servers_tab::run_apart(&["/no/such".to_string()], |_| {}).is_err());
    pump_until_idle();
}

fn nothing_to_use_and_a_finished_agent() {
    let note = "Update Switchyard on build-box to use servers.";
    let page = open(1000, |data| {
        let fake = data.servers.as_mut().unwrap();
        let list = fake.lists.get_mut(&data.sessions[0].id).unwrap();
        list.usable = false;
        list.note = Some(note.into());
    });
    assert_eq!(text_of(&page, "sy-servers-note"), note);
    assert!(!get::<gtk::Button>(&page, "sy-server-try:s1").is_sensitive());
    assert!(!get::<gtk::Button>(&page, "sy-server-open:s3").is_sensitive());
    assert!(get::<gtk::Button>(&page, "sy-server-edit:s1").is_sensitive());
    assert!(there(&page, "sy-servers-add"));
    close(page);

    let note = "This agent is finished. Its passwords are deleted.";
    let page = open(1000, |data| {
        data.sessions[0].state = SessionState::Done;
        let fake = data.servers.as_mut().unwrap();
        let list = fake.lists.get_mut(&data.sessions[0].id).unwrap();
        list.usable = false;
        list.note = Some(note.into());
    });
    assert_eq!(text_of(&page, "sy-servers-note"), note);
    assert!(there(&page, "sy-server:s1"), "the list stays");
    assert!(!there(&page, "sy-servers-intro"), "it reaches nothing now");
    let buttons = on_screen(&page, &|w| {
        let name = w.widget_name();
        let of_a_row = name.starts_with("sy-server-") && name.contains(':');
        w.is::<gtk::Button>() && (of_a_row || name == "sy-servers-add")
    });
    assert!(buttons.is_empty(), "no buttons");
    close(page);
}

fn twenty_long_names_fit_a_narrow_panel() {
    let page = open(400, |data| {
        // The list comes after the panel was drawn empty.
        data.method_delays
            .insert(method::SERVERS_LIST.into(), Duration::from_millis(200));
        let fake = data.servers.as_mut().unwrap();
        let list = fake.lists.get_mut(&data.sessions[0].id).unwrap();
        list.servers[1].name = "a-very-long-name-of-forty-letters-abcdef".into();
        list.servers[1].address = "2001:db8:1234:5678:9abc:def0:1234:5678".into();
        for n in list.servers.len()..20 {
            let id = format!("x{n}");
            list.servers
                .push(server(&id, &format!("server-{n}"), "ssh", "192.0.2.17"));
        }
    });
    let tab = named(&page.root(), "sy-servers");
    let (least, ..) = tab.measure(gtk::Orientation::Horizontal, -1);
    assert!(least <= 300, "{least} pixels wide at the least");
    let card = page.card();
    let edge = card.width();
    let rows = on_screen(&page, &|w| w.widget_name().starts_with("sy-server:"));
    assert_eq!(rows.len(), 20);
    let mut bottom = f32::MIN;
    for row in &rows {
        let bounds = row.compute_bounds(&card).unwrap();
        assert!(
            bounds.y() >= bottom,
            "{} lies over another",
            row.widget_name()
        );
        bottom = bounds.y() + bounds.height();
        for part in all(row, &|w| w.is::<gtk::Button>() || w.is::<gtk::Label>()) {
            if !part.is_mapped() {
                continue;
            }
            let b = part.compute_bounds(&card).unwrap();
            assert!(
                b.x() >= 0.0 && (b.x() + b.width()) <= edge as f32,
                "{} is cut off",
                part.widget_name()
            );
        }
    }
    // A long name is cut before the tag, on one line.
    let long: gtk::Label = named(&named(&page.root(), "sy-server:s2"), "sy-server-name")
        .downcast()
        .unwrap();
    assert!(long.layout().is_ellipsized(), "the name is cut");
    assert_eq!(long.layout().line_count(), 1);
    // Every button takes the keyboard and has words.
    for button in all(&tab, &|w| w.is::<gtk::Button>() && w.is_mapped()) {
        let button = button.downcast::<gtk::Button>().unwrap();
        assert!(button.is_focusable() && button.label().is_some());
    }
    close(page);
}
