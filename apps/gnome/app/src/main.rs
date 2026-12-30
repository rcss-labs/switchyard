//! Switchyard for GNOME: a native GTK 4 and libadwaita front end for Switchyard Core.

mod account_marks;
mod agent;
#[cfg(test)]
mod agent_kinds_tests;
mod answering;
mod attach_ui;
mod aws_card;
#[cfg(test)]
mod aws_tests;
mod boards_page;
mod boards_setting;
#[cfg(test)]
mod boards_tests;
mod branches_page;
mod bundle_tell;
mod bundles_tab;
// Calendar and held notifications
mod calendar_card;
#[cfg(test)]
mod calendar_tests;
mod collision_views;
mod connectors;
#[cfg(test)]
mod connectors_tests;
mod conversation_list;
mod copies;
#[cfg(test)]
mod copies_tests;
mod ctx;
mod database_form;
mod desktop_search;
mod dialogs;
mod disconnected;
mod engine_tabs;
#[cfg(test)]
mod engine_tests;
mod environment_tab;
mod extensions;
mod files;
mod files_tab;
mod fit;
mod graph;
mod limit_choice;
#[cfg(test)]
mod limit_choice_tests;
mod switch_offers;
#[cfg(test)]
mod switch_offers_tests;
// Calendar and held notifications
mod hold_row;
mod icon_count;
mod in_line;
mod inbox;
#[cfg(test)]
mod insight_tests;
mod insight_ui;
mod item_actions;
#[cfg(test)]
mod item_actions_tests;
mod item_view;
#[cfg(test)]
mod item_view_tests;
mod jump;
#[cfg(test)]
mod jump_tests;
mod kind_notes;
#[cfg(test)]
mod later_tests;
mod leaving;
mod limit_typing;
mod limits_view;
mod log_reader;
mod machine;
mod markdown_view;
mod multi_select;
mod notify;
#[cfg(test)]
mod notify_tests;
mod panel;
#[cfg(test)]
mod panel_tests;
mod place_open;
#[cfg(test)]
mod place_tests;
mod plainterm;
#[cfg(test)]
mod plainterm_tests;
mod plan;
#[cfg(test)]
mod plan_tests;
mod programs;
mod pull_notices;
mod pull_panel;
#[cfg(test)]
mod pull_tests;
mod question;
mod question_card;
#[cfg(test)]
mod question_tests;
mod questions_page;
#[cfg(test)]
mod questions_page_tests;
mod quit;
mod ready_card;
mod routine_form;
mod routines_page;
#[cfg(test)]
mod routines_tests;
mod running_card;
mod runterm;
mod search_page;
#[cfg(test)]
mod search_tests;
mod server_form;
mod servers_tab;
#[cfg(test)]
mod servers_tests;
mod settings;
mod sidebar;
#[cfg(test)]
mod sidebar_tests;
mod start_sheet;
#[cfg(test)]
mod start_tests;
mod steps_view;
mod suggest_ui;
mod teach_dialog;
mod telemetry_page;
#[cfg(test)]
mod telemetry_tests;
mod tell_field;
mod template_editor;
mod template_use;
mod templates_page;
#[cfg(test)]
mod templates_tests;
mod terminal;
mod terminal_look;
mod theme;
mod tickets;
mod timeline;
#[cfg(test)]
mod tools_tests;
mod tray;
mod tunnels;
mod updates;
mod usage;
mod util;
mod watch;
#[cfg(test)]
mod watch_tests;
mod window;
mod workers_canvas;
mod workers_panel;

use adw::prelude::*;
use app_core::client::{default_socket_path, ClientConfig};
use app_core::controller::Controller;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::rc::Rc;

const APP_ID: &str = "com.rcsslabs.switchyard";

fn main() -> glib::ExitCode {
    // First, while this process has only one thread: changing the environment is safe only then.
    let place = place_open::from_env();
    // Before anything can replace the file this process runs from.
    updates::remember_executable();
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.add_main_option(
        "screen",
        glib::Char::from(0u8),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        "Open straight to a screen: inbox[:ITEM[:PIXELS]], usage, machine, files, agent:ID[:PANEL[:bottom|filled|fit|WORKER]|::ask|::answer], settings[:PAGE], calendar[:PIXELS|:add|:disconnect], new-agent, send:ITEM",
        Some("SCREEN"),
    );
    let screen: Rc<RefCell<Option<String>>> = Rc::default();
    let screen_for_options = screen.clone();
    app.connect_handle_local_options(move |_, options| {
        if let Ok(Some(value)) = options.lookup::<String>("screen") {
            *screen_for_options.borrow_mut() = Some(value);
        }
        -1
    });

    app.connect_startup(|_| {
        adw::init().ok();
        theme::install();
        gtk::Window::set_default_icon_name(APP_ID);
    });

    let window: Rc<RefCell<Option<Rc<window::MainWindow>>>> = Rc::default();
    let controller_slot: Rc<RefCell<Option<Controller>>> = Rc::default();
    // The place asked of this start, which is opened once the window is there.
    let asked = Rc::new(RefCell::new(place.clone()));
    let (running, core) = (window.clone(), controller_slot.clone());
    let weak = app.downgrade();
    app.add_action(&place_open::action(move |place, text| {
        if running.borrow().is_none() {
            if let Some(app) = weak.upgrade() {
                app.activate();
            }
        }
        let win = running.borrow().clone();
        let controller = core.borrow().clone();
        if let (Some(win), Some(controller)) = (win, controller) {
            place_open::open(&win, &controller, place, text, false);
        }
    }));
    app.connect_activate(move |app| {
        if let Some(existing) = window.borrow().as_ref() {
            existing.present();
            return;
        }
        let controller = Controller::new(ClientConfig::new(default_socket_path()));
        let win = window::MainWindow::new(app, controller.clone());
        install_actions(app, &win);
        win.present();
        // Without `--screen` the place also picks the page the app starts with.
        let asked = asked.borrow_mut().take();
        let by_place = asked.is_some() && screen.borrow().is_none();
        if !by_place {
            win.start_selection(screen.borrow().as_deref());
        }
        if let Some((place, text)) = asked {
            place_open::open(&win, &controller, place, text, by_place);
        }

        // Tray: optional, silent when no host exists.
        let (command_tx, command_rx) = async_channel::unbounded();
        let (handle_tx, handle_rx) = async_channel::bounded(1);
        tray::start(command_tx, handle_tx);
        let weak = Rc::downgrade(&win);
        glib::spawn_future_local(async move {
            if let Ok(handle) = handle_rx.recv().await {
                if let Some(win) = weak.upgrade() {
                    win.attach_tray(handle);
                }
            }
        });
        let weak = Rc::downgrade(&win);
        glib::spawn_future_local(async move {
            while let Ok(command) = command_rx.recv().await {
                match weak.upgrade() {
                    Some(win) => win.handle_tray(command),
                    None => break,
                }
            }
        });

        controller.start();
        *controller_slot.borrow_mut() = Some(controller);
        *window.borrow_mut() = Some(win);
    });
    // A second start with a place hands it to the app that runs, and ends.
    if let Some((place, text)) = &place {
        if let Some(ended) = place_open::to_running(&app, place, text) {
            return ended;
        }
    }
    // Pictures from the clipboard are this app's own files.
    attach_ui::sweep();
    app.connect_shutdown(|_| attach_ui::sweep());
    app.run()
}

fn install_actions(app: &adw::Application, win: &Rc<window::MainWindow>) {
    use ctx::{SettingsPage, UiCommand};
    let add = |name: &str, accel: Option<&str>, run: Box<dyn Fn()>| {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(move |_, _| run());
        app.add_action(&action);
        if let Some(accel) = accel {
            app.set_accels_for_action(&format!("app.{name}"), &[accel]);
        }
    };
    let w = Rc::downgrade(win);
    add(
        "new-agent",
        Some("<Control><Shift>n"),
        Box::new({
            let w = w.clone();
            move || {
                if let Some(win) = w.upgrade() {
                    win.command(UiCommand::NewAgent);
                }
            }
        }),
    );
    add(
        "search",
        Some("<Control><Shift>f"),
        Box::new({
            let w = w.clone();
            move || {
                if let Some(win) = w.upgrade() {
                    win.command(UiCommand::FocusSearch);
                }
            }
        }),
    );
    add(
        "jump",
        Some("<Control><Shift>k"),
        Box::new({
            let w = w.clone();
            move || {
                if let Some(win) = w.upgrade() {
                    win.jump();
                }
            }
        }),
    );
    add(
        "settings",
        Some("<Control><Shift>comma"),
        Box::new({
            let w = w.clone();
            move || {
                if let Some(win) = w.upgrade() {
                    win.command(UiCommand::OpenSettings(SettingsPage::General));
                }
            }
        }),
    );
    add(
        "about",
        None,
        Box::new({
            let w = w.clone();
            move || {
                if let Some(win) = w.upgrade() {
                    show_about(&win.window);
                }
            }
        }),
    );
    let quit_app = app.clone();
    add(
        "show-window",
        None,
        Box::new({
            let w = w.clone();
            move || {
                if let Some(win) = w.upgrade() {
                    win.window.present();
                }
            }
        }),
    );
    add(
        "quit",
        Some("<Control><Shift>q"),
        Box::new({
            let w = w.clone();
            move || match w.upgrade() {
                Some(win) => win.quit_app(),
                None => quit_app.quit(),
            }
        }),
    );

    // Calendar and held notifications
    for (name, to) in [
        ("open-waiting", UiCommand::OpenQuestions),
        (
            "open-calendar",
            UiCommand::OpenSettings(SettingsPage::Sources),
        ),
    ] {
        let w = w.clone();
        add(
            name,
            None,
            Box::new(move || {
                if let Some(win) = w.upgrade() {
                    win.notice_clicked();
                    win.command(to.clone());
                    win.window.present();
                }
            }),
        );
    }

    // Notification clicks.
    app.add_action(&win.answer_action());
    let open = gio::SimpleAction::new("open-routine", Some(glib::VariantTy::STRING));
    let weak = w.clone();
    open.connect_activate(move |_, parameter| {
        let Some(name) = parameter.and_then(|p| p.get::<String>()) else {
            return;
        };
        if let Some(win) = weak.upgrade() {
            win.notice_clicked();
            win.command(UiCommand::OpenRoutine(name));
            win.window.present();
        }
    });
    app.add_action(&open);
    let open = gio::SimpleAction::new("ask-agent", Some(glib::VariantTy::STRING));
    let weak = w.clone();
    open.connect_activate(move |_, parameter| {
        let Some(id) = parameter.and_then(|p| p.get::<String>()) else {
            return;
        };
        if let Some(win) = weak.upgrade() {
            win.notice_clicked();
            win.command(UiCommand::AskAgent(id));
        }
    });
    app.add_action(&open);
    let open = gio::SimpleAction::new("open-connector", Some(glib::VariantTy::STRING));
    let weak = w.clone();
    open.connect_activate(move |_, parameter| {
        let service = parameter
            .and_then(|p| p.get::<String>())
            .and_then(|name| app_core::connectors::Service::from_name(&name));
        if let (Some(win), Some(service)) = (weak.upgrade(), service) {
            win.notice_clicked();
            win.command(UiCommand::OpenConnector(service));
            win.window.present();
        }
    });
    app.add_action(&open);
    let open = gio::SimpleAction::new("open-pull", Some(glib::VariantTy::STRING));
    let weak = w.clone();
    open.connect_activate(move |_, parameter| {
        let Some(id) = parameter.and_then(|p| p.get::<String>()) else {
            return;
        };
        if let Some(win) = weak.upgrade() {
            win.notice_clicked();
            win.command(UiCommand::OpenAgent(
                id,
                Some(app_core::panel::Panel::PullRequest),
            ));
            win.window.present();
        }
    });
    app.add_action(&open);
    let open = gio::SimpleAction::new("open-agent", Some(glib::VariantTy::STRING));
    open.connect_activate(move |_, parameter| {
        let Some(id) = parameter.and_then(|p| p.get::<String>()) else {
            return;
        };
        if let Some(win) = w.upgrade() {
            win.notice_clicked();
            win.command(UiCommand::OpenAgent(id, None));
            win.window.present();
        }
    });
    app.add_action(&open);
}

fn show_about(parent: &adw::ApplicationWindow) {
    let about = adw::AboutDialog::new();
    about.set_application_name("Switchyard");
    about.set_application_icon("com.rcsslabs.switchyard");
    about.set_developer_name("RCSS Labs");
    about.set_version(env!("CARGO_PKG_VERSION"));
    about.set_website("https://github.com/rcss-labs/switchyard");
    about.set_license_type(gtk::License::MitX11);
    about.set_comments("Coordinate, route and safely dispatch your AI coding agents.");
    about.present(Some(parent));
}
