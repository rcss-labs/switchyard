//! Freeing the disk on screen, against the fake Core. Called from the one test that owns GTK
//! (`runterm::tests`).

use crate::copies::{DiskPage, RemovedBar};
use crate::ctx::SettingsPage;
use crate::panel_tests::{all, named, Page};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::settings::SettingsView;
use adw::prelude::*;
use app_core::controller::Controller;
use app_core::testing::{enable_copies, FakeCore, FakeData};
use std::rc::Rc;
use switchyard_proto::*;

struct Screen {
    core: FakeCore,
    controller: Controller,
    page: Rc<DiskPage>,
    /// As the application's: the dialog is drawn inside it.
    window: adw::Window,
    _dir: tempfile::TempDir,
}

impl Screen {
    fn new(edit: impl FnOnce(&mut FakeData)) -> Screen {
        let dir = tempfile::tempdir().unwrap();
        let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
            enable_copies(data);
            edit(data);
        });
        let page = DiskPage::new(ctx);
        let window = adw::Window::new();
        window.set_default_size(900, 900);
        window.set_content(Some(&page.root));
        window.present();
        pump_until("the page", || page.root.is_mapped());
        let screen = Screen {
            core,
            controller,
            page,
            window,
            _dir: dir,
        };
        screen.until("the list", |s| s.controller.snapshot().disk.list.is_some());
        screen
    }

    fn settle(&self) {
        for _ in 0..3 {
            self.page.refresh(&self.controller.snapshot());
            pump_until_idle();
        }
    }

    fn until(&self, what: &str, mut done: impl FnMut(&Screen) -> bool) {
        pump_until(what, || {
            self.page.refresh(&self.controller.snapshot());
            done(self)
        });
        self.settle();
    }

    fn root(&self) -> gtk::Widget {
        self.page.root.clone().upcast()
    }

    fn dialog(&self) -> gtk::Widget {
        self.page.dialog().expect("a confirmation").upcast()
    }

    fn click(&self, name: &str) {
        named(&self.root(), name)
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        self.settle();
    }

    fn in_dialog<T: IsA<gtk::Widget>>(&self, name: &str) -> T {
        named(&self.dialog(), name).downcast().ok().unwrap()
    }

    fn freed(&self) -> Vec<serde_json::Value> {
        let methods = self.core.methods_called();
        let count = methods.iter().filter(|m| *m == "copies.free").count();
        (0..count.min(1))
            .filter_map(|_| self.core.last_params("copies.free"))
            .chain((1..count).map(|_| serde_json::Value::Null))
            .collect()
    }

    fn end_job(&self, edit: impl FnOnce(&mut Copies)) {
        edit(&mut self.core.data().copies.as_mut().unwrap().copies);
        self.core.say_copies(true);
    }
}

/// Everything written under `root`.
fn texts(root: &gtk::Widget) -> Vec<String> {
    all(root, &|w| w.is::<gtk::Label>() && w.get_visible())
        .into_iter()
        .map(|w| w.downcast::<gtk::Label>().unwrap())
        .map(|l| l.text().to_string())
        .collect()
}

fn says(root: &gtk::Widget, wanted: &str) -> bool {
    texts(root).iter().any(|t| t.contains(wanted))
}

fn has(root: &gtk::Widget, name: &str) -> bool {
    !all(root, &|w| w.widget_name() == name).is_empty()
}

fn the_list_offers_only_what_can_go() {
    let screen = Screen::new(|data| {
        let list = data
            .copies
            .as_mut()
            .unwrap()
            .copies
            .copies
            .as_mut()
            .unwrap();
        list[3].only_here[0].names = vec!["<b>bold</b>\n.env".into()];
    });
    let root = screen.root();
    // a 14 + b 12 + e 7 (partial) + f 5.
    let free: gtk::Button = named(&root, "sy-disk-free").downcast().unwrap();
    assert_eq!(
        free.label().as_deref(),
        Some("Free more than 38 GB\u{2026}")
    );
    assert!(says(&root, "4 are merged and have no changes"));
    assert!(says(&root, "studio: update Switchyard there"));
    assert!(has(&root, "sy-copy-free-a"));
    assert!(!has(&root, "sy-copy-free-c"), "a kept copy is not offered");
    assert!(says(&root, "2 commits only here"));
    // The first three, then the rest.
    assert!(!has(&root, "sy-disk-row-d"));
    screen.click("sy-disk-more");
    screen.click("sy-disk-names-d");
    assert!(
        says(&screen.root(), "<b>bold</b>\\n.env"),
        "{:?}",
        texts(&root)
    );
    screen.window.close();
}

fn the_confirmation_shows_every_path_and_sends_what_stayed_ticked() {
    let screen = Screen::new(|_| {});
    screen.click("sy-disk-free");
    let dialog = screen.dialog();
    for folder in [
        "DO-4501-eks-addons",
        "fix-uploads",
        "old-lint-rules",
        "spike-cache",
    ] {
        assert!(
            texts(&dialog)
                .iter()
                .any(|t| t.starts_with("/home/dev/switchyard/worktrees/") && t.ends_with(folder)),
            "{folder}"
        );
    }
    assert!(says(&dialog, "1 agent will be finished"));
    assert!(says(&dialog, "can be brought back for 7 days"));
    assert!(screen.page.dialog().unwrap().default_widget().is_none());
    let confirm: gtk::Button = screen.in_dialog("sy-copy-confirm");
    // Return on the button does not confirm.
    let controllers = confirm.observe_controllers();
    let keys = (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .filter_map(|c| c.downcast::<gtk::EventControllerKey>().ok())
        .find(|c| c.name().as_deref() == Some("sy-no-return"))
        .expect("Return is held back");
    let held = keys.emit_by_name::<bool>(
        "key-pressed",
        &[
            &gtk::glib::translate::IntoGlib::into_glib(gtk::gdk::Key::Return),
            &0u32,
            &gtk::gdk::ModifierType::empty(),
        ],
    );
    assert!(held);
    let check: gtk::CheckButton = screen.in_dialog("sy-copy-check-e");
    check.set_active(false);
    screen.settle();
    let confirm: gtk::Button = screen.in_dialog("sy-copy-confirm");
    assert_eq!(confirm.label().as_deref(), Some("Free 31 GB"));
    confirm.emit_clicked();
    confirm.emit_clicked();
    screen.until("the job", |s| s.controller.snapshot().disk.running());
    assert_eq!(
        screen.freed(),
        [serde_json::json!({"ids": ["a", "b", "f"]})],
        "once"
    );
    assert!(screen.page.dialog().is_none());
    assert!(says(&screen.root(), "Removing\u{2026}"));
    assert!(says(&screen.root(), "Waiting its turn"));
    assert!(says(&screen.root(), "0 of 3"));
    screen.click("sy-disk-stop");
    screen.until("stopping", |s| {
        says(&s.root(), "Stopping after this copy\u{2026}")
    });
    // Kept at the last moment.
    screen.end_job(|c| {
        c.copies.as_mut().unwrap().retain(|c| c.id != "a");
        let job = c.job.as_mut().unwrap();
        (job.current, job.done, job.freed_bytes) = (None, 2, 14_000_000_000);
        job.finished_at = Some(chrono::Utc::now());
        job.results = vec![
            FreeResult {
                id: "a".into(),
                state: FreeState::Removed,
                removed: true,
                reason: None,
            },
            FreeResult {
                id: "b".into(),
                state: FreeState::Kept,
                removed: false,
                reason: Some("1 new file".into()),
            },
        ];
    });
    screen.until("the result", |s| says(&s.root(), "Freed 14 GB."));
    assert!(says(
        &screen.root(),
        "1 copy was kept: shop-api \u{b7} fix-uploads, 1 new file."
    ));
    assert!(says(&screen.root(), "Kept: 1 new file"));
    assert!(says(&screen.root(), "Stopped before the other 1."));
    screen.click("sy-disk-result-ok");
    assert!(!says(&screen.root(), "Freed 14 GB."));
    screen.window.close();
}

fn a_list_that_changed_is_shown_again() {
    let screen = Screen::new(|_| {});
    screen.click("sy-disk-free");
    screen.end_job(|c| c.copies.as_mut().unwrap()[0].branch = Some("other".into()));
    screen.until("the change", |s| {
        s.controller.snapshot().disk.confirmation_changed()
    });
    let confirm: gtk::Button = screen.in_dialog("sy-copy-confirm");
    assert!(!confirm.is_sensitive());
    assert!(says(
        &screen.dialog(),
        "The list changed while you were looking."
    ));
    let again: gtk::Button = screen.in_dialog("sy-copy-shownew");
    again.emit_clicked();
    screen.settle();
    assert!(says(&screen.dialog(), "infra \u{b7} other"));
    let confirm: gtk::Button = screen.in_dialog("sy-copy-confirm");
    assert!(confirm.is_sensitive());
    let cancel: gtk::Button = screen.in_dialog("sy-copy-cancel");
    cancel.emit_clicked();
    screen.settle();
    assert!(screen.page.dialog().is_none());
    assert!(screen.freed().is_empty());
    // Escape drops the question too.
    screen.click("sy-disk-free");
    screen.page.dialog().unwrap().close();
    pump_until("the question to be dropped", || {
        screen.controller.snapshot().disk.confirmation.is_none()
    });
    screen.settle();
    assert!(screen.page.dialog().is_none());
    // Leaving the page drops the question.
    screen.click("sy-disk-free");
    screen.window.set_content(gtk::Widget::NONE);
    pump_until_idle();
    assert!(screen.controller.snapshot().disk.confirmation.is_none());
    screen.window.close();
}

fn a_lost_connection_says_it_is_not_known() {
    let screen = Screen::new(|_| {});
    screen.click("sy-disk-free");
    let confirm: gtk::Button = screen.in_dialog("sy-copy-confirm");
    confirm.emit_clicked();
    screen.until("the job", |s| s.controller.snapshot().disk.running());
    screen.core.stop_accepting();
    screen.core.kick_clients();
    screen.until("not known", |s| {
        says(&s.root(), "Not known whether it was removed")
    });
    assert!(!says(&screen.root(), "Kept: 1"));
    assert!(!named(&screen.root(), "sy-copy-free-a").get_visible());
    screen.window.close();
}

fn a_removed_copy_is_brought_back_from_the_list_and_from_its_agent() {
    let screen = Screen::new(|_| {});
    assert!(says(&screen.root(), "Removed in the last 7 days"));
    let last = screen.core.data().sessions.last().unwrap().clone();
    let dir = tempfile::tempdir().unwrap();
    let (_core, _controller, ctx, _) = rig_with_agent(dir.path(), |_| {});
    // The bar needs only the state it is given.
    let bar = RemovedBar::new(ctx);
    let mut state = screen.controller.snapshot();
    bar.update(&state, &last);
    let root: gtk::Widget = bar.root.clone().upcast();
    assert!(bar.root.get_visible());
    assert!(says(&root, "Its copy was removed on "));
    let back = named(&root, "sy-copy-bar-back");
    assert!(back.get_visible());
    state.disk.removed[0].removed_at -= chrono::Duration::days(8);
    let mut old = last.clone();
    old.copy_removed_at = Some(chrono::Utc::now() - chrono::Duration::days(8));
    bar.update(&state, &old);
    assert!(!back.get_visible(), "after 7 days there is no way back");
    let mut scratch = last.clone();
    scratch.workspace_kind = WorkspaceKind::Scratch;
    bar.update(&state, &scratch);
    assert!(!back.get_visible());
    assert!(says(&root, "A scratch folder cannot be brought back."));
    let mut there = last.clone();
    there.copy_removed_at = None;
    bar.update(&state, &there);
    assert!(!bar.root.get_visible());
    screen.click("sy-disk-back-r");
    screen.until("it to be back", |s| {
        !says(&s.root(), "Removed in the last 7 days")
    });
    screen.window.close();
}

fn the_settings_have_the_page_only_when_core_can_do_it() {
    let disk = SettingsPage::from_name("disk").expect("the Disk page");
    assert_eq!(disk.title(), "Free disk space");
    for can in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (_core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
            if can {
                enable_copies(data);
            }
        });
        let view = SettingsView::new(ctx);
        let window = gtk::Window::new();
        window.set_default_size(1100, 700);
        window.set_child(Some(&view.root));
        window.present();
        view.show_page(disk);
        let root: gtk::Widget = view.root.clone().upcast();
        pump_until("the page", || {
            view.refresh(&controller.snapshot());
            !can || has(&root, "sy-disk-total")
        });
        let tab = all(&root, &|w| {
            w.downcast_ref::<gtk::ToggleButton>()
                .is_some_and(|b| b.label().as_deref() == Some("Disk"))
        });
        assert_eq!(tab.first().is_some_and(|t| t.get_visible()), can);
        assert_eq!(
            SettingsPage::offered(&controller.snapshot()).contains(&disk),
            can
        );
        assert_eq!(says(&root, "Old copies of the code"), can);
        window.destroy();
        controller.stop();
    }
}

fn an_agents_page_says_its_copy_was_removed() {
    let page = Page::new(900, |data| {
        enable_copies(data);
        let at = chrono::Utc::now() - chrono::Duration::days(1);
        data.sessions[0].copy_removed_at = Some(at);
        let id = data.sessions[0].id.clone();
        let fake = data.copies.as_mut().unwrap();
        fake.copies.removed[0].session_id = Some(id);
    });
    // Nothing is read for a page that does not show the copies.
    pump_until("the page", || {
        page.view.refresh(&page.controller.snapshot());
        named(&page.root(), "sy-copy-bar").get_visible()
    });
    assert!(page.controller.snapshot().disk.list.is_none());
    let root = page.root();
    assert!(named(&root, "sy-copy-bar").get_visible());
    assert!(says(&root, "Its copy was removed on "));
    page.click("sy-copy-bar-back");
    pump_until("it to be asked back", || {
        let methods = page._core.methods_called();
        methods.iter().any(|m| m == "copies.restore")
    });
    page.close();
}

fn lists(screen: &Screen) -> usize {
    let methods = screen.core.methods_called();
    methods.iter().filter(|m| *m == "copies.list").count()
}

fn the_list_is_read_each_time_the_page_comes() {
    let screen = Screen::new(|_| {});
    assert_eq!(lists(&screen), 1);
    screen.window.set_content(gtk::Widget::NONE);
    pump_until_idle();
    screen.window.set_content(Some(&screen.page.root));
    screen.until("read anew", |s| lists(s) == 2);
    screen.window.close();
}

fn the_page_fits_a_narrow_window() {
    let screen = Screen::new(|_| {});
    let (min, ..) = screen.page.root.measure(gtk::Orientation::Horizontal, -1);
    assert!(min <= 360, "needs {min} pixels");
    screen.window.close();
}

fn a_change_draws_only_what_differs_and_keeps_the_menu_open() {
    let screen = Screen::new(|_| {});
    let row = named(&screen.root(), "sy-disk-row-a");
    let menu: gtk::MenuButton = named(&screen.root(), "sy-disk-menu-a").downcast().unwrap();
    menu.popup();
    pump_until_idle();
    let open = || menu.popover().is_some_and(|p| p.is_visible());
    assert!(open());
    // A size arrives, and another copy is being removed.
    screen.end_job(|c| c.copies.as_mut().unwrap()[1].bytes = Some(99_000_000_000));
    screen.until("the size", |s| says(&s.root(), "99 GB"));
    screen.end_job(|c| {
        c.copies.as_mut().unwrap()[0].bytes = Some(77_000_000_000);
        c.job = Some(FreeJob {
            total: 1,
            done: 0,
            freed_bytes: 0,
            current: Some("b".into()),
            stopping: false,
            finished_at: None,
            results: vec![],
        });
    });
    screen.until("the job", |s| says(&s.root(), "Removing\u{2026}"));
    assert_eq!(named(&screen.root(), "sy-disk-row-a"), row, "the same row");
    assert!(says(&row, "77 GB"));
    assert!(open(), "the menu stays");
    assert!(
        !named(menu.popover().unwrap().upcast_ref(), "sy-copy-free-a").get_visible(),
        "nothing is freed while a job runs"
    );
    screen.window.close();
}

pub(crate) fn freeing_the_disk() {
    the_list_is_read_each_time_the_page_comes();
    the_page_fits_a_narrow_window();
    a_change_draws_only_what_differs_and_keeps_the_menu_open();
    the_list_offers_only_what_can_go();
    the_confirmation_shows_every_path_and_sends_what_stayed_ticked();
    a_list_that_changed_is_shown_again();
    a_lost_connection_says_it_is_not_known();
    a_removed_copy_is_brought_back_from_the_list_and_from_its_agent();
    the_settings_have_the_page_only_when_core_can_do_it();
    an_agents_page_says_its_copy_was_removed();
}
