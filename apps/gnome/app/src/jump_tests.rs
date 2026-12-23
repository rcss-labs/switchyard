//! The jump field in a real window, over a real terminal widget. Called from the one test that owns
//! GTK (`runterm::tests`).

use crate::answering::Answering;
use crate::jump::Jump;
use crate::panel_tests::{all, named};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::terminal::Terminals;
use adw::prelude::*;
use app_core::jump::JumpAction;
use app_core::testing::enable_questions;
use std::cell::RefCell;
use std::rc::Rc;

pub fn the_jump_field() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, controller, ctx, _) = rig_with_agent(dir.path(), enable_questions);
    let answering = Answering::new(ctx.clone(), Terminals::new(ctx.clone()));
    let taken: Rc<RefCell<Vec<JumpAction>>> = Rc::default();
    let record = taken.clone();
    let jump = Jump::new(ctx, answering, move |action| {
        record.borrow_mut().push(action)
    });
    let terminal = vte::Terminal::new();
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&terminal));
    overlay.add_overlay(&jump.root);
    let window = gtk::Window::new();
    window.set_default_size(900, 700);
    window.set_child(Some(&overlay));
    window.present();
    pump_until("the window", || terminal.is_mapped());
    terminal.grab_focus();
    pump_until_idle();
    let focused = || gtk::prelude::GtkWindowExt::focus(&window);
    let at_terminal = || focused().is_some_and(|f| f == *terminal.upcast_ref::<gtk::Widget>());
    assert!(at_terminal());

    let root: gtk::Widget = jump.root.clone().upcast();
    let field = || {
        named(&root, "sy-jump-field")
            .downcast::<gtk::SearchEntry>()
            .unwrap()
    };
    let key = |key: gtk::gdk::Key| {
        let controllers = jump.root.observe_controllers();
        let keys = (0..controllers.n_items())
            .filter_map(|i| controllers.item(i))
            .filter_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
            .next()
            .expect("the field's keys");
        keys.emit_by_name::<bool>(
            "key-pressed",
            &[
                &gtk::glib::translate::IntoGlib::into_glib(key),
                &0u32,
                &gtk::gdk::ModifierType::empty(),
            ],
        );
        pump_until_idle();
    };
    let rows = || all(&root, &|w| w.is::<gtk::ListBoxRow>()).len();

    // Escape gives the keyboard back.
    jump.open();
    pump_until_idle();
    assert!(jump.is_open() && !at_terminal());
    assert!(focused().is_some_and(|f| f.is_ancestor(&field())));
    assert!(rows() > 3);
    key(gtk::gdk::Key::Escape);
    assert!(!jump.is_open() && at_terminal());

    // Return takes the action that the typed word names, not a new agent; the keyboard is back.
    jump.open();
    field().set_text("refresh");
    pump_until_idle();
    key(gtk::gdk::Key::Return);
    assert_eq!(taken.borrow().as_slice(), [JumpAction::RefreshInbox]);
    assert!(!jump.is_open() && at_terminal());

    // Down and Up move the choice.
    jump.open();
    field().set_text("something nobody has");
    pump_until_idle();
    assert_eq!(rows(), 1);
    key(gtk::gdk::Key::Down);
    key(gtk::gdk::Key::Return);
    assert_eq!(
        taken.borrow().last(),
        Some(&JumpAction::NewAgent {
            task: "something nobody has".into()
        })
    );
    window.destroy();
    controller.stop();
    a_terminal_that_starts_under_the_field_does_not_take_the_keyboard();
}

fn a_terminal_that_starts_under_the_field_does_not_take_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        enable_questions(data);
        data.wanted_on_register = vec![];
    });
    let terminals = Terminals::new(ctx.clone());
    let answering = Answering::new(ctx.clone(), terminals.clone());
    let jump = Jump::new(ctx, answering, |_| {});
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&terminals.root));
    overlay.add_overlay(&jump.root);
    let window = gtk::Window::new();
    window.set_default_size(900, 700);
    window.set_child(Some(&overlay));
    window.present();
    let session = controller.snapshot().agents["q-command"].clone();
    terminals.show(&session, true);
    jump.open();
    pump_until_idle();
    let field = named(jump.root.upcast_ref(), "sy-jump-field");
    let focused = || gtk::prelude::GtkWindowExt::focus(&window);
    let in_field = || focused().is_some_and(|f| f.is_ancestor(&field));
    assert!(in_field());
    let start = || {
        terminals.run_for_test("q-command", vec!["cat".into()]);
        pump_until("the program", || terminals.typable("q-command").is_some());
        pump_until_idle();
    };
    start();
    assert!(in_field(), "the words and Return stay out of the agent");

    // With the keyboard nowhere, the terminal takes it.
    jump.close();
    gtk::prelude::GtkWindowExt::set_focus(&window, gtk::Widget::NONE);
    start();
    let terminal = terminals.typable("q-command").unwrap();
    assert!(focused().is_some_and(|f| f == *terminal.upcast_ref::<gtk::Widget>()));
    window.destroy();
    controller.stop();
}
