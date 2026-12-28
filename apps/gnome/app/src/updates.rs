//! Updates in the app: the banner, the release notes, the Settings group and the restart of the app
//! once Core was replaced. Core downloads and installs; what to say and when to restart is decided
//! in `app_core::updates`.

use crate::ctx::{on_main, Ctx, UiCommand};
use crate::util::*;
use adw::prelude::*;
use app_core::markdown::to_pango;
use app_core::state::AppState;
use app_core::terminalhost::{quit_dialog, QuitAnswer, QuitReason};
use app_core::updates::{
    https_url, last_checked_text, relaunch_command, without_deleted_suffix, Banner,
};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;

static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();

/// Called first thing in `main`. After an update the running file was replaced, so the system would
/// report "... (deleted)" for it: the path has to be read before that can happen.
pub fn remember_executable() {
    let path = std::env::current_exe().unwrap_or_default();
    let _ = EXECUTABLE.set(without_deleted_suffix(&path));
}

/// Starts the app again once this process has exited, so that the single-instance registration is free.
pub fn start_again_after_exit() -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let exe = EXECUTABLE
        .get()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("The location of the app is not known.")?;
    let (program, args) = relaunch_command(exe, std::process::id());
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        // Its own process group, so closing this app or its terminal does not reach it.
        .process_group(0)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// "Update Now" and "Try Again": Core does the rest and reports progress.
pub fn update_now(ctx: &Rc<Ctx>, version: &str) {
    let state = ctx.controller.snapshot();
    // With agents in this app's terminals the update stops them: working ones are named first. The
    // shells of the plain terminals end when the app starts again: that is asked here, and once.
    let shells = ctx.open_shells.get();
    if let Some(question) = quit_dialog(&state, QuitReason::Update, shells) {
        let (ctx, version) = (ctx.clone(), version.to_string());
        crate::quit::present(&ctx.toasts.clone(), &question, move |answer| {
            if answer == QuitAnswer::Quit {
                ctx.shells_agreed.set(shells);
                install(&ctx, &version, state.direct_terminal());
            }
        });
        return;
    }
    install(ctx, version, state.direct_terminal());
}

fn install(ctx: &Rc<Ctx>, version: &str, stop_agents: bool) {
    let version = version.to_string();
    let controller = ctx.controller.clone();
    let ctx = ctx.clone();
    on_main(
        move |done| controller.install_update(&version, stop_agents, done),
        move |result| {
            if let Err(e) = result {
                // Nothing is installed: what was agreed to is not agreed to any more.
                ctx.shells_agreed.set(0);
                ctx.report(&e);
            }
        },
    );
}

/// "Check Now": asks Core to look for a release, then says what it found.
pub fn check_now(ctx: &Rc<Ctx>, then: impl FnOnce() + 'static) {
    let controller = ctx.controller.clone();
    let ctx = ctx.clone();
    on_main(
        move |done| controller.check_for_updates(done),
        move |result| {
            match result {
                Ok(status) if status.available.is_none() && status.error.is_none() => {
                    ctx.toast("Switchyard is up to date.")
                }
                Ok(_) => {}
                Err(e) => ctx.report(&e),
            }
            then();
        },
    );
}

/// The release notes: untrusted Markdown, shown through the same converter as briefs and plans.
pub fn show_notes(anchor: &impl IsA<gtk::Widget>, version: &str, notes: &str, url: &str) {
    let dialog = adw::Dialog::new();
    dialog.set_title(&format!("What's New in Switchyard {version}"));
    dialog.set_content_width(480);
    dialog.set_content_height(420);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    let text = gtk::Label::new(None);
    text.set_wrap(true);
    text.set_xalign(0.0);
    text.set_yalign(0.0);
    if notes.trim().is_empty() {
        text.set_text("The release has no notes.");
        text.add_css_class("dim-label");
    } else {
        text.set_markup(&to_pango(notes));
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_start(18);
    body.set_margin_end(18);
    body.set_margin_top(12);
    body.set_margin_bottom(18);
    body.append(&text);
    if let Some(url) = https_url(url) {
        let open = gtk::Button::with_label("Open Release Page");
        open.set_halign(gtk::Align::Start);
        open.connect_clicked(move |_| open_uri(&url));
        body.append(&open);
    }
    toolbar.set_content(Some(&scrolled(&body)));
    dialog.set_child(Some(&toolbar));
    dialog.present(Some(anchor));
}

fn notes_of(ctx: &Ctx) -> (String, String) {
    ctx.controller
        .snapshot()
        .update
        .and_then(|u| u.available)
        .map(|a| (a.notes, a.url))
        .unwrap_or_default()
}

/// The quiet message across the top of the window.
pub struct UpdateBanner {
    pub root: gtk::Box,
    row: gtk::Box,
    ctx: Rc<Ctx>,
    signature: Cell<u64>,
}

fn banner_button(label: &str, suggested: bool) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_valign(gtk::Align::Center);
    if suggested {
        button.add_css_class("suggested-action");
    }
    button
}

impl UpdateBanner {
    pub fn new(ctx: Rc<Ctx>) -> Rc<UpdateBanner> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.add_css_class("sy-banner");
        root.add_css_class("info");
        root.set_visible(false);
        root.update_property(&[gtk::accessible::Property::Label("Switchyard update")]);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        root.append(&row);
        Rc::new(UpdateBanner {
            root,
            row,
            ctx,
            signature: Cell::new(0),
        })
    }

    pub fn refresh(&self, state: &AppState) {
        let banner = if state.is_connected() {
            state.update_banner()
        } else {
            None
        };
        let sig = crate::ctx::signature(&banner);
        if sig == self.signature.get() {
            return;
        }
        self.signature.set(sig);
        clear_box(&self.row);
        while let Some(extra) = self.row.next_sibling() {
            self.root.remove(&extra);
        }
        self.root.remove_css_class("error");
        let Some(banner) = banner else {
            self.root.set_visible(false);
            return;
        };
        self.root.set_visible(true);
        let text = gtk::Label::new(Some(&banner.message()));
        text.set_xalign(0.0);
        text.set_hexpand(true);
        text.set_wrap(true);
        text.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        text.set_selectable(true);
        text.add_css_class("heading");
        self.row.append(&text);

        let busy = banner.is_busy();
        let ctx = self.ctx.clone();
        let (notes, url) = notes_of(&ctx);
        let primary = |label: &str, version: &str| {
            let button = banner_button(label, true);
            button.set_sensitive(!busy);
            let (ctx, version) = (ctx.clone(), version.to_string());
            button.connect_clicked(move |_| update_now(&ctx, &version));
            button
        };
        let whats_new = |version: &str| {
            let button = banner_button("What's New", false);
            button.set_sensitive(!busy);
            let (version, notes, url) = (version.to_string(), notes.clone(), url.clone());
            button.connect_clicked(move |b| show_notes(b, &version, &notes, &url));
            button
        };
        let later = || {
            let button = banner_button("Later", false);
            button.set_sensitive(!busy);
            let ctx = ctx.clone();
            button.connect_clicked(move |_| ctx.controller.dismiss_update());
            button
        };
        match &banner {
            Banner::Available { version, .. } => {
                self.row.append(&primary("Update Now", version));
                self.row.append(&whats_new(version));
                self.row.append(&later());
            }
            Banner::Downloading { version, percent } => {
                self.row.append(&primary("Update Now", version));
                self.row.append(&whats_new(version));
                self.row.append(&later());
                let bar = gtk::ProgressBar::new();
                bar.set_fraction(f64::from(percent.unwrap_or(0)) / 100.0);
                bar.update_property(&[gtk::accessible::Property::Label("Download progress")]);
                self.root.append(&bar);
            }
            Banner::Installing { version } => {
                self.row.append(&primary("Update Now", version));
                self.row.append(&whats_new(version));
                self.row.append(&later());
            }
            Banner::Failed { version, .. } => {
                self.root.add_css_class("error");
                self.row.append(&primary("Try Again", version));
                self.row.append(&whats_new(version));
                self.row.append(&later());
            }
            Banner::Blocked {
                version,
                release_url,
                ..
            } => {
                if let Some(url) = release_url.clone() {
                    let open = banner_button("Open Release Page", true);
                    open.connect_clicked(move |_| open_uri(&url));
                    self.row.append(&open);
                }
                self.row.append(&whats_new(version));
                self.row.append(&later());
            }
            Banner::Updated { .. } => {
                let restart = banner_button("Restart Switchyard", true);
                let ctx = ctx.clone();
                restart.connect_clicked(move |_| ctx.command(UiCommand::RestartApp));
                self.row.append(&restart);
            }
        }
    }
}

/// The "Updates" group of Settings > General.
pub struct UpdateGroup {
    pub group: adw::PreferencesGroup,
    pub switch: adw::SwitchRow,
    ctx: Rc<Ctx>,
    version: adw::ActionRow,
    checked: adw::ActionRow,
    check: gtk::Button,
    status: adw::ActionRow,
    action: gtk::Button,
    problem: adw::ActionRow,
}

impl UpdateGroup {
    pub fn new(ctx: Rc<Ctx>, check_for_updates: bool) -> Rc<UpdateGroup> {
        let group = group("Updates", "");
        let version = adw::ActionRow::new();
        version.set_title("Version");
        let checked = adw::ActionRow::new();
        checked.set_title("Last checked");
        let check = gtk::Button::with_label("Check Now");
        check.set_valign(gtk::Align::Center);
        checked.add_suffix(&check);
        let switch = adw::SwitchRow::new();
        switch.set_title("Check for updates automatically");
        switch.set_subtitle("Looks shortly after Core starts and every six hours.");
        switch.set_active(check_for_updates);
        let status = adw::ActionRow::new();
        status.set_title_lines(0);
        let action = gtk::Button::new();
        action.set_valign(gtk::Align::Center);
        status.add_suffix(&action);
        let problem = adw::ActionRow::new();
        problem.set_title("The last check did not work");
        problem.set_subtitle_lines(0);
        group.add(&version);
        group.add(&checked);
        group.add(&switch);
        group.add(&status);
        group.add(&problem);
        let view = Rc::new(UpdateGroup {
            group,
            switch,
            ctx,
            version,
            checked,
            check,
            status,
            action,
            problem,
        });
        let weak = Rc::downgrade(&view);
        view.check.connect_clicked(move |button| {
            let Some(view) = weak.upgrade() else { return };
            button.set_sensitive(false);
            let button = button.clone();
            check_now(&view.ctx, move || button.set_sensitive(true));
        });
        let ctx = view.ctx.clone();
        view.action.connect_clicked(move |_| {
            // Read what is on offer now, not what was on offer when the page was built.
            match ctx.controller.snapshot().update_banner_ignoring_later() {
                Some(Banner::Available { version, .. } | Banner::Failed { version, .. }) => {
                    ctx.controller.show_update_again();
                    update_now(&ctx, &version)
                }
                Some(Banner::Blocked {
                    release_url: Some(url),
                    ..
                }) => open_uri(&url),
                Some(Banner::Updated { .. }) => ctx.command(UiCommand::RestartApp),
                _ => {}
            }
        });
        view
    }

    pub fn refresh(&self, state: &AppState) {
        let Some(update) = state.update.as_ref().filter(|_| !state.updates_unsupported) else {
            // A Core without the update methods: no update UI.
            self.group.set_visible(false);
            return;
        };
        self.group.set_visible(true);
        let app_version = state.update_ui.app_version.as_str();
        let version = if update.current_version.is_empty() || update.current_version == app_version
        {
            format!("Switchyard {app_version}")
        } else {
            format!("Switchyard {app_version} (Core {})", update.current_version)
        };
        self.version.set_subtitle(&version);
        self.checked
            .set_subtitle(&last_checked_text(update, chrono::Utc::now()));
        let banner = state.update_banner_ignoring_later();
        match &banner {
            Some(banner) => {
                self.status.set_visible(true);
                self.status
                    .set_title(&gtk::glib::markup_escape_text(&banner.message()));
                let (label, enabled) = match banner {
                    Banner::Available { .. } => ("Update Now", true),
                    Banner::Failed { .. } => ("Try Again", true),
                    Banner::Blocked { release_url, .. } => {
                        ("Open Release Page", release_url.is_some())
                    }
                    Banner::Updated { .. } => ("Restart Switchyard", true),
                    Banner::Downloading { .. } | Banner::Installing { .. } => ("Update Now", false),
                };
                self.action.set_label(label);
                self.action.set_sensitive(enabled);
            }
            None => self.status.set_visible(false),
        }
        // A failed check without an offer has no banner, so its reason is shown here.
        let failed_check = update
            .error
            .as_deref()
            .filter(|e| !e.trim().is_empty() && !matches!(banner, Some(Banner::Failed { .. })));
        self.problem.set_visible(failed_check.is_some());
        if let Some(error) = failed_check {
            self.problem
                .set_subtitle(&gtk::glib::markup_escape_text(error));
        }
    }
}
