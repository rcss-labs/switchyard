//! "Search old work": the list of results and the conversation that is read, in a real window
//! against the fake Core. Called from the one test that owns GTK (`runterm::tests`).

use crate::panel_tests::{all, named};
use crate::runterm::tests::{pump_until, pump_until_idle, rig_with_agent};
use crate::search_page::SearchPage;
use adw::prelude::*;
use app_core::testing::{FakeData, FakeSearch};
use std::rc::Rc;
use std::time::Duration;
use switchyard_proto::method;

struct Rig {
    core: app_core::testing::FakeCore,
    controller: app_core::controller::Controller,
    page: Rc<SearchPage>,
    ctx: Rc<crate::ctx::Ctx>,
    window: gtk::Window,
    _dir: tempfile::TempDir,
}

fn rig(edit: impl FnOnce(&mut FakeData)) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let (core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
        data.search = Some(FakeSearch::sample());
        edit(data);
    });
    let page = SearchPage::new(ctx.clone());
    page.set_pause(Duration::from_millis(60));
    let window = gtk::Window::new();
    window.set_default_size(900, 650);
    window.set_child(Some(&page.root));
    window.present();
    pump_until("the page to be on screen", || page.root.is_mapped());
    Rig {
        core,
        controller,
        page,
        ctx,
        window,
        _dir: dir,
    }
}

impl Rig {
    fn root(&self) -> gtk::Widget {
        self.page.root.clone().upcast()
    }

    /// The page follows Core, as the window makes it follow.
    fn until(&self, what: &str, mut done: impl FnMut() -> bool) {
        pump_until(what, || {
            self.page.refresh(&self.controller.snapshot());
            done()
        });
        pump_until_idle();
        self.page.refresh(&self.controller.snapshot());
        pump_until_idle();
    }

    fn texts(&self) -> Vec<String> {
        all(&self.root(), &|w| w.is_mapped())
            .into_iter()
            .filter_map(|w| w.downcast_ref::<gtk::Label>().map(|l| l.text().to_string()))
            .collect()
    }

    fn says(&self, text: &str) -> bool {
        self.texts().iter().any(|t| t.contains(text))
    }

    fn there(&self, name: &str) -> bool {
        all(&self.root(), &|w| w.widget_name() == name && w.is_mapped()).len() == 1
    }

    fn click(&self, name: &str) {
        named(&self.root(), name)
            .downcast::<gtk::Button>()
            .expect("a button")
            .emit_clicked();
        pump_until_idle();
    }

    fn type_words(&self, words: &str) {
        named(&self.root(), "sy-search-words")
            .downcast::<gtk::SearchEntry>()
            .unwrap()
            .set_text(words);
    }

    fn asked(&self, method: &str) -> usize {
        self.core
            .methods_called()
            .iter()
            .filter(|m| *m == method)
            .count()
    }

    fn close(self) {
        self.window.destroy();
        self.controller.stop();
    }
}

fn finds_filters_and_says_how_the_index_is() {
    let rig = rig(|_| {});
    rig.until("the index", || rig.says("4 conversations indexed"));
    assert_eq!(rig.asked(method::SEARCH_QUERY), 0);
    rig.type_words("mult");
    rig.type_words("multipart");
    rig.until("the hits", || rig.says("Send large files in parts"));
    assert_eq!(
        rig.asked(method::SEARCH_QUERY),
        1,
        "after the typing pause, once"
    );
    assert!(rig.says("Only this computer is searched. Not searched: build-mini."));
    assert!(rig.says("The original is gone") && rig.says("Timeouts behind the proxy"));
    assert!(rig.says("shop-api · Claude Code"), "{:?}", rig.texts());
    // The words are marked.
    let marked = all(&rig.root(), &|w| {
        w.downcast_ref::<gtk::Label>()
            .is_some_and(|l| l.uses_markup() && l.label().contains("<b>multipart</b>"))
    });
    assert!(!marked.is_empty());

    named(&rig.root(), "sy-search-agent")
        .downcast::<gtk::DropDown>()
        .unwrap()
        .set_selected(2);
    rig.until("only Codex", || !rig.says("Send large files in parts"));
    assert!(rig.says("Timeouts behind the proxy"));
    rig.type_words("zebra");
    rig.until("nothing", || rig.says("Nothing has all of these words."));
    rig.type_words(" ");
    rig.until("no results", || rig.says("Finds what was said"));
    rig.close();
}

fn a_long_conversation_is_read_at_its_matches() {
    let rig = rig(|_| {});
    rig.type_words("needle");
    rig.until("the hit", || rig.there("sy-search-read-claude:dd4"));
    rig.click("sy-search-read-claude:dd4");
    rig.until("the conversation", || rig.says("Match 1 of 3"));
    let mapped = |n: u32| rig.there(&format!("sy-search-message-{n}"));
    let marked_on_screen = || {
        all(&rig.root(), &|w| {
            w.is_mapped()
                && w.downcast_ref::<gtk::Label>()
                    .is_some_and(|l| l.uses_markup() && l.label().contains("<b>needle</b>"))
        })
        .iter()
        .any(|label| {
            label
                .compute_bounds(&rig.page.root)
                // In the upper half, with what follows it below.
                .is_some_and(|b| b.y() > 0.0 && b.y() < 400.0)
        })
    };
    rig.until("the first match", || mapped(2500) && marked_on_screen());
    rig.click("sy-search-next");
    // A page away, and a message of a megabyte: the row with the word is what is shown.
    rig.until("the second match", || {
        rig.says("Match 2 of 3") && marked_on_screen()
    });
    let rows = all(&rig.root(), &|w| {
        w.widget_name().starts_with("sy-search-message-")
    })
    .len();
    assert!(rows < 300, "rows are made on demand: {rows}");
    rig.click("sy-search-next");
    rig.until("the third", || rig.says("Match 3 of 3") && mapped(4400));
    // Previous then Next quickly: the last click wins.
    rig.click("sy-search-prev");
    rig.click("sy-search-prev");
    rig.click("sy-search-next");
    pump_until_idle();
    rig.until("the second again", || rig.says("Match 2 of 3"));
    std::thread::sleep(Duration::from_millis(100));
    rig.until("it stays", || rig.says("Match 2 of 3"));
    rig.close();
}

fn results_keep_their_place_and_hebrew_reads_from_the_right() {
    let rig = rig(|data| {
        let search = data.search.as_mut().unwrap();
        let sample = search.conversations[0].clone();
        search.conversations.extend((0..12).map(|n| {
            let mut copy = sample.clone();
            copy.key = format!("claude:copy{n}");
            copy
        }));
    });
    rig.type_words("multipart");
    rig.until("the hits", || rig.there("sy-search-read-claude:cc3"));
    let scroll = named(&rig.root(), "sy-search-results")
        .downcast::<gtk::ScrolledWindow>()
        .unwrap();
    scroll.vadjustment().set_value(300.0);
    pump_until_idle();
    rig.click("sy-search-read-claude:cc3");
    rig.until("the conversation", || rig.there("sy-search-message-0"));
    let hebrew = all(&rig.root(), &|w| {
        w.is_mapped()
            && w.downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.text().starts_with("העלאת"))
    });
    assert_eq!(hebrew[0].direction(), gtk::TextDirection::Rtl);
    rig.click("sy-search-back");
    rig.until("the results", || {
        rig.there("sy-search-more") || rig.says("Send large files")
    });
    assert_eq!(scroll.vadjustment().value(), 300.0);
    rig.close();
}

fn continues_or_says_why_not() {
    let rig = rig(|data| {
        data.search.as_mut().unwrap().conversations[2].folder_exists = false;
    });
    rig.type_words("multipart");
    rig.until("the hits", || rig.there("sy-search-continue-claude:aa1"));
    assert!(
        rig.there("sy-search-other-claude:cc3"),
        "its folder is gone"
    );
    assert!(!rig.there("sy-search-continue-codex:bb2"));
    rig.click("sy-search-continue-claude:aa1");
    rig.until("an agent to have it", || {
        rig.there("sy-search-open-claude:aa1")
    });
    rig.page.continue_in("claude:cc3", Some("/tmp".into()));
    rig.until("the other", || rig.there("sy-search-open-claude:cc3"));
    assert_eq!(
        rig.core.last_params(method::SEARCH_CONTINUE).unwrap()["folder"],
        "/tmp"
    );
    // Somebody else got there first: Core's sentence is shown.
    rig.page.continue_in("claude:aa1", None);
    rig.until("why not", || {
        rig.says("an agent of Switchyard has this conversation")
    });
    rig.close();
}

fn a_late_continue_moves_nobody() {
    let rig = rig(|data| {
        data.method_delays
            // Longer than a busy computer takes to hide the page.
            .insert(method::SEARCH_CONTINUE.into(), Duration::from_secs(3));
    });
    rig.type_words("multipart");
    rig.until("the hits", || rig.there("sy-search-continue-claude:aa1"));
    rig.click("sy-search-continue-claude:aa1");
    // To another page.
    rig.page.root.set_visible(false);
    rig.until("the answer to be said", || {
        rig.ctx
            .said
            .borrow()
            .iter()
            .any(|t| t.ends_with("was continued."))
    });
    rig.close();
}

fn deleting_the_index_asks_and_searches_again_once() {
    let rig = rig(|_| {});
    rig.type_words("multipart");
    rig.until("the hits", || rig.says("Send large files in parts"));
    let asked = rig.asked(method::SEARCH_QUERY);
    rig.click("sy-search-delete");
    let dialog = rig.page.confirmation().expect("asked first");
    assert!(dialog.body().contains("built again"));
    assert_eq!(rig.asked(method::SEARCH_REBUILD), 0);
    dialog.emit_by_name::<()>("response", &[&"confirm"]);
    rig.until("the index to be read", || {
        rig.says("Reading old conversations: 0 of 4")
    });
    assert_eq!(rig.asked(method::SEARCH_QUERY), asked, "the index is empty");
    let mut status = rig.core.data().search.as_ref().unwrap().status.clone();
    status.indexing = false;
    rig.core.data().search.as_mut().unwrap().status = status.clone();
    for _ in 0..2 {
        rig.core
            .push_event(&switchyard_proto::Event::SearchIndexChanged(status.clone()));
    }
    rig.until("the search again", || {
        rig.asked(method::SEARCH_QUERY) == asked + 1
    });
    std::thread::sleep(Duration::from_millis(100));
    rig.until("and only once", || rig.says("conversations indexed"));
    assert_eq!(rig.asked(method::SEARCH_QUERY), asked + 1);
    rig.close();

    let old = self::rig(|data| data.search = None);
    old.until("what is said", || old.says("Search needs a newer Core"));
    old.close();
}

/// The sidebar row and the button in Settings are there only with a Core that can search.
fn offered_in_the_sidebar_and_in_settings() {
    for can in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (_core, controller, ctx, _) = rig_with_agent(dir.path(), |data| {
            data.search = can.then(FakeSearch::sample);
        });
        pump_until("the settings", || controller.snapshot().settings.is_some());
        let state = controller.snapshot();
        let sidebar = crate::sidebar::Sidebar::new(ctx.clone());
        sidebar.refresh(&state);
        let settings = crate::settings::SettingsView::new(ctx);
        settings.show_page(crate::ctx::SettingsPage::General);
        settings.refresh(&state);
        let found = |root: &gtk::Box, name: &str| {
            all(root.upcast_ref(), &|w| w.widget_name() == name).len()
        };
        assert_eq!(found(&sidebar.root, "search"), usize::from(can));
        assert_eq!(
            found(&settings.root, "sy-settings-delete-index"),
            usize::from(can)
        );
        controller.stop();
    }
}

pub(crate) fn search_old_work() {
    offered_in_the_sidebar_and_in_settings();
    finds_filters_and_says_how_the_index_is();
    a_long_conversation_is_read_at_its_matches();
    results_keep_their_place_and_hebrew_reads_from_the_right();
    continues_or_says_why_not();
    a_late_continue_moves_nobody();
    deleting_the_index_asks_and_searches_again_once();
    a_removed_agent_is_not_offered_and_the_computer_filter_keeps_its_name();
}

fn a_removed_agent_is_not_offered_and_the_computer_filter_keeps_its_name() {
    let rig = rig(|data| {
        let mut host = data.hosts[0].clone();
        host.name = "studio".into();
        data.hosts.push(host);
    });
    rig.type_words("multipart");
    rig.until("the hits", || rig.there("sy-search-continue-claude:aa1"));
    rig.click("sy-search-continue-claude:aa1");
    rig.until("an agent to have it", || {
        rig.there("sy-search-open-claude:aa1")
    });
    rig.core
        .push_event(&switchyard_proto::Event::SessionRemoved {
            id: "continued-claude-aa1".into(),
        });
    rig.until("no agent to open", || {
        !rig.there("sy-search-open-claude:aa1") && rig.there("sy-search-continue-claude:aa1")
    });

    let computer = named(&rig.root(), "sy-search-host")
        .downcast::<gtk::DropDown>()
        .unwrap();
    let shown = || {
        computer
            .selected_item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string().to_string())
            .unwrap_or_default()
    };
    let count = || computer.model().map_or(0, |m| m.n_items());
    let before = count();
    // The last one is the computer added above.
    computer.set_selected(before - 1);
    assert_eq!(shown(), "studio");
    let mut host = rig.core.data().hosts[0].clone();
    host.name = "attic".into();
    rig.core
        .push_event(&switchyard_proto::Event::HostChanged(host));
    rig.until("the new computer", || count() == before + 1);
    assert_eq!(shown(), "studio", "still filtered by it");
    rig.close();
}
