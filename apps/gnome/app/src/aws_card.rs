//! The AWS card of Settings. The words and what is saved are in `app_core::aws`. Every name of a
//! profile comes from the owner's AWS configuration and is shown as plain text.

use crate::connectors::{plain, set_code, CardView};
use crate::ctx::{on_main, signature, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::aws::*;
use app_core::connectors::Service;
use app_core::state::{AppState, Connectors};
use app_core::{RpcError, RpcResult};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use switchyard_proto::{AwsProfile, AwsSettings, ConnectorStatus};

pub struct AwsCard {
    ctx: Rc<Ctx>,
    pub root: gtk::Box,
    pub status: Rc<CardView>,
    profiles: adw::PreferencesGroup,
    profile_rows: RefCell<Vec<ProfileRow>>,
    /// Why there are no profiles, or that Core did not answer.
    none: gtk::Label,
    none_row: adw::PreferencesRow,
    again: gtk::Button,
    regions: adw::EntryRow,
    alarms: gtk::Switch,
    tag: adw::EntryRow,
    value: adw::EntryRow,
    alarm_line: gtk::Label,
    alarm_line_row: adw::PreferencesRow,
    costs: gtk::Switch,
    check_with: adw::ExpanderRow,
    cost_rows: RefCell<Vec<(String, adw::ActionRow, gtk::CheckButton)>>,
    from: adw::EntryRow,
    amount_error_row: adw::PreferencesRow,
    cost_line: gtk::Label,
    /// What the owner changed and has not saved.
    draft: RefCell<AwsDraft>,
    /// Told when an amount that could not be saved was corrected.
    amount_fixed: RefCell<Option<Box<dyn Fn()>>>,
    /// Set while the card draws, so that its own changes are not taken for the owner's.
    drawing: Cell<bool>,
    last: Cell<u64>,
}

/// One profile: its name and switch, and under them what is wrong with it.
struct ProfileRow {
    name: String,
    row: adw::PreferencesRow,
    switch: gtk::Switch,
    detail: gtk::Label,
    problem: gtk::Label,
    command_line: gtk::Box,
    command: gtk::Label,
}

impl ProfileRow {
    fn new(ctx: &Rc<Ctx>, name: &str) -> ProfileRow {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
        column.set_margin_top(8);
        column.set_margin_bottom(8);
        column.set_margin_start(12);
        column.set_margin_end(12);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        words.set_hexpand(true);
        let detail = plain("");
        detail.add_css_class("dim-label");
        detail.add_css_class("caption");
        detail.set_widget_name(&format!("sy-aws-detail-{name}"));
        words.append(&plain(name));
        words.append(&detail);
        let switch = gtk::Switch::new();
        switch.set_valign(gtk::Align::Center);
        switch.set_widget_name(&format!("sy-aws-profile-{name}"));
        switch.update_property(&[gtk::accessible::Property::Label(name)]);
        line.append(&words);
        line.append(&switch);
        let problem = plain("");
        problem.add_css_class("sy-conn-problem");
        problem.set_widget_name(&format!("sy-aws-problem-{name}"));
        let command_line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let command = plain("");
        command.add_css_class("monospace");
        command.set_selectable(true);
        command.set_hexpand(true);
        command.set_widget_name(&format!("sy-aws-command-{name}"));
        let copy = gtk::Button::with_label(COPY_COMMAND);
        copy.set_valign(gtk::Align::Center);
        copy.set_widget_name(&format!("sy-aws-copy-of-{name}"));
        let (ctx, said) = (ctx.clone(), command.clone());
        copy.connect_clicked(move |button| {
            button.clipboard().set_text(&said.text());
            ctx.toast("Command copied");
        });
        command_line.append(&command);
        command_line.append(&copy);
        column.append(&line);
        column.append(&problem);
        column.append(&command_line);
        let row = adw::PreferencesRow::new();
        row.set_activatable(false);
        row.set_focusable(false);
        row.set_child(Some(&column));
        ProfileRow {
            name: name.to_string(),
            row,
            switch,
            detail,
            problem,
            command_line,
            command,
        }
    }
}

/// The switch beside a heading, which names it.
fn heading_switch(group: &adw::PreferencesGroup, name: &str) -> gtk::Switch {
    let switch = gtk::Switch::new();
    switch.set_valign(gtk::Align::Center);
    switch.set_widget_name(name);
    let title = group.title();
    switch.update_property(&[gtk::accessible::Property::Label(&title)]);
    group.set_header_suffix(Some(&switch));
    switch
}

fn entry(title: &str, name: &str) -> adw::EntryRow {
    let row = adw::EntryRow::new();
    row.set_title(title);
    row.set_widget_name(name);
    row
}

/// A wrapped line of text as a row of a list.
fn line_row(name: &str) -> (gtk::Label, adw::PreferencesRow) {
    let line = plain("");
    line.set_widget_name(name);
    line.set_margin_top(8);
    line.set_margin_bottom(8);
    line.set_margin_start(12);
    line.set_margin_end(12);
    let row = adw::PreferencesRow::new();
    row.set_activatable(false);
    row.set_focusable(false);
    row.set_child(Some(&line));
    (line, row)
}

/// A quiet note under a group.
fn note(text: &str, name: &str) -> gtk::Label {
    let note = plain(text);
    note.set_widget_name(name);
    note.add_css_class("dim-label");
    note.add_css_class("caption");
    note
}

/// The decimal sign of the owner's locale; GTK has set the locale when it started.
fn decimal_sign() -> char {
    /// The first member of C's `struct lconv`.
    #[repr(C)]
    struct Lconv {
        decimal_point: *const std::ffi::c_char,
    }
    extern "C" {
        fn localeconv() -> *const Lconv;
    }
    // SAFETY: `localeconv` answers a struct that lives as long as the program and whose first
    // member is a string; both are read at once, on the one thread that uses the locale.
    let sign = unsafe { std::ffi::CStr::from_ptr((*localeconv()).decimal_point) };
    sign.to_str()
        .ok()
        .and_then(|s| s.chars().next())
        .unwrap_or('.')
}

impl AwsCard {
    pub fn new(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>) -> Rc<AwsCard> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        root.set_widget_name("sy-aws-card");

        let status = CardView::new(ctx, parent, Service::Aws);
        let head = group(Service::Aws.title(), "");
        head.add(&status.row);
        root.append(&head);

        let profiles = group(PROFILES, "");
        let (none, none_row) = line_row("sy-aws-none");
        let again = gtk::Button::with_label("Try again");
        again.set_widget_name("sy-aws-again");
        again.set_halign(gtk::Align::End);
        again.set_margin_bottom(8);
        again.set_margin_end(12);
        let why = gtk::Box::new(gtk::Orientation::Vertical, 0);
        none_row.set_child(None::<&gtk::Widget>);
        why.append(&none);
        why.append(&again);
        none_row.set_child(Some(&why));
        profiles.add(&none_row);
        root.append(&profiles);
        let regions = entry(REGION_NAMES, "sy-aws-regions");
        let of_regions = group(REGIONS, REGIONS_HINT);
        of_regions.add(&regions);
        root.append(&of_regions);

        let of_alarms = group(ALARMS, "");
        let alarms = heading_switch(&of_alarms, "sy-aws-alarms");
        let tag = entry(TAG, "sy-aws-tag");
        let value = entry(VALUE, "sy-aws-value");
        value.update_property(&[gtk::accessible::Property::Placeholder(ANY)]);
        // An entry row has its title for a placeholder, so what empty means stands beside it.
        let any = dim_label(ANY);
        any.set_widget_name("sy-aws-any");
        value.add_suffix(&any);
        value.connect_changed(move |row| any.set_visible(row.text().is_empty()));
        let (alarm_line, alarm_line_row) = line_row("sy-aws-alarm-line");
        of_alarms.add(&tag);
        of_alarms.add(&value);
        of_alarms.add(&alarm_line_row);
        root.append(&of_alarms);

        let of_costs = group(COSTS, "");
        let costs = heading_switch(&of_costs, "sy-aws-costs");
        let check_with = adw::ExpanderRow::new();
        check_with.set_use_markup(false);
        check_with.set_title(CHECK_WITH);
        check_with.set_widget_name("sy-aws-check-with");
        let from = entry(FROM, "sy-aws-from");
        from.set_input_purpose(gtk::InputPurpose::Number);
        from.add_prefix(&dim_label("$"));
        let (amount_error, amount_error_row) = line_row("sy-aws-from-error");
        amount_error.set_text(AMOUNT_PROBLEM);
        amount_error.add_css_class("sy-conn-problem");
        amount_error_row.set_visible(false);
        let (cost_line, cost_line_row) = line_row("sy-aws-cost-line");
        of_costs.add(&check_with);
        of_costs.add(&from);
        of_costs.add(&amount_error_row);
        of_costs.add(&cost_line_row);
        root.append(&of_costs);
        root.append(&note(MANAGEMENT, "sy-aws-management"));
        root.append(&note(NO_MONITOR, "sy-aws-no-monitor"));
        let monitor = gtk::LinkButton::with_label(MONITOR_PAGE, MONITOR_TITLE);
        monitor.set_halign(gtk::Align::Start);
        monitor.add_css_class("sy-link");
        root.append(&monitor);

        let card = Rc::new(AwsCard {
            ctx: ctx.clone(),
            root,
            status,
            profiles,
            profile_rows: RefCell::default(),
            none,
            none_row,
            again,
            regions,
            alarms,
            tag,
            value,
            alarm_line,
            alarm_line_row,
            costs,
            check_with,
            cost_rows: RefCell::default(),
            from,
            amount_error_row,
            cost_line,
            draft: RefCell::default(),
            amount_fixed: RefCell::default(),
            drawing: Cell::new(false),
            last: Cell::new(0),
        });
        card.connect();
        card
    }

    fn connect(self: &Rc<Self>) {
        // Each time the card comes on screen: the file of the profiles may have changed.
        let ctx = self.ctx.clone();
        self.root.connect_map(move |_| ctx.controller.load_aws());
        let ctx = self.ctx.clone();
        self.again
            .connect_clicked(move |_| ctx.controller.load_aws());

        // "Connect" and "Check" ask AWS about what is stored: that is saved first.
        let weak = Rc::downgrade(self);
        self.status.set_before_asking(move |go| {
            if let Some(card) = weak.upgrade() {
                card.save(go);
            }
        });

        type Switch = fn(&mut AwsDraft, bool);
        let switches: [(&gtk::Switch, Switch); 2] = [
            (&self.alarms, |d, on| d.alarms = Some(on)),
            (&self.costs, |d, on| d.costs = Some(on)),
        ];
        for (switch, change) in switches {
            let weak = Rc::downgrade(self);
            switch.connect_active_notify(move |switch| {
                if let Some(card) = weak.upgrade() {
                    card.edit(|draft, _| change(draft, switch.is_active()));
                }
            });
        }

        type Text = fn(&mut AwsDraft) -> &mut Option<String>;
        let texts: [(&adw::EntryRow, Text); 4] = [
            (&self.regions, |d| &mut d.regions),
            (&self.tag, |d| &mut d.tag_key),
            (&self.value, |d| &mut d.tag_value),
            (&self.from, |d| &mut d.amount),
        ];
        for (row, field) in texts {
            let weak = Rc::downgrade(self);
            row.connect_changed(move |row| {
                if let Some(card) = weak.upgrade() {
                    card.edit(|draft, _| *field(draft) = Some(row.text().to_string()));
                }
            });
        }
    }

    /// Takes one change of the owner's into the draft and draws what follows from it. A field that
    /// says what is stored again is no change.
    fn edit(self: &Rc<Self>, change: impl FnOnce(&mut AwsDraft, &AppState)) {
        if self.drawing.get() {
            return;
        }
        let state = self.ctx.controller.snapshot();
        let was_wrong = self.amount_is_wrong();
        {
            let mut draft = self.draft.borrow_mut();
            change(&mut draft, &state);
            let stored = stored(&state);
            let in_use = regions_in_use(&state, &stored);
            let same = |text: &Option<String>, core: &str| text.as_deref() == Some(core);
            if same(&draft.regions, &in_use) {
                draft.regions = None;
            }
            if same(&draft.tag_key, &stored.tag_key) {
                draft.tag_key = None;
            }
            if same(&draft.tag_value, &stored.tag_value) {
                draft.tag_value = None;
            }
            if same(
                &draft.amount,
                &amount_text(stored.cost_min_usd, decimal_sign()),
            ) {
                draft.amount = None;
            }
            if draft.alarms == Some(stored.alarms) {
                draft.alarms = None;
            }
            if draft.costs == Some(stored.costs) {
                draft.costs = None;
            }
        }
        self.refresh(&state);
        if was_wrong && !self.amount_is_wrong() {
            self.status.clear_save_failure();
            if let Some(fixed) = self.amount_fixed.borrow().as_ref() {
                fixed();
            }
        }
    }

    pub fn set_amount_fixed(&self, fixed: impl Fn() + 'static) {
        *self.amount_fixed.borrow_mut() = Some(Box::new(fixed));
    }

    fn amount_is_wrong(&self) -> bool {
        let draft = self.draft.borrow();
        let typed = draft.amount.as_ref();
        typed.is_some_and(|typed| parse_amount(typed, decimal_sign()).is_none())
    }

    /// Saves what the owner changed, and answers when Core's answer counts again.
    pub fn save(self: &Rc<Self>, done: Box<dyn FnOnce(RpcResult<()>)>) {
        let state = self.ctx.controller.snapshot();
        let sent = self.draft.borrow().clone();
        let changes = match sent.changes(&stored(&state), decimal_sign()) {
            Ok(changes) => changes,
            Err(why) => return done(Err(RpcError::Local(why.into()))),
        };
        if changes.is_empty() {
            return done(Ok(()));
        }
        let (card, controller) = (self.clone(), self.ctx.controller.clone());
        on_main(
            move |answer| controller.save_aws(changes, answer),
            move |result: RpcResult<()>| {
                if result.is_ok() {
                    card.draft.borrow_mut().saved(&sent);
                    card.status.clear_save_failure();
                }
                card.refresh(&card.ctx.controller.snapshot());
                done(result);
            },
        );
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        if !state.aws_is_older_than_the_save() {
            self.draft.borrow_mut().answered();
        }
        let none = state.aws.as_ref().is_some_and(|a| a.profiles.is_empty());
        self.status.set_no_connect(none);
        self.status.refresh(state);
        let settings = stored(state);
        let draft = self.draft.borrow().clone();
        let now = chrono::Local::now();
        let entry = entry_of(state);
        let sig = signature(&(
            &settings,
            &draft,
            &entry,
            &state.aws,
            &state.aws_error,
            now.date_naive(),
        ));
        if sig == self.last.replace(sig) {
            return;
        }
        self.drawing.set(true);
        self.draw(state, &settings, &draft, &now);
        self.drawing.set(false);
    }

    fn draw(
        self: &Rc<Self>,
        state: &AppState,
        settings: &AwsSettings,
        draft: &AwsDraft,
        now: &chrono::DateTime<chrono::Local>,
    ) {
        let answer = state.aws.as_ref();
        let profiles = answer.map(|a| a.profiles.as_slice()).unwrap_or_default();
        self.show_profiles(profiles, draft);
        let why = match (&state.aws_error, answer) {
            // The last known list stays below.
            (Some(_), _) => Some("Core did not answer.".to_string()),
            (None, None) => Some("Loading...".into()),
            (None, Some(a)) => a.profiles.is_empty().then(|| NO_PROFILE.to_string()),
        };
        set_code(&self.none, why.as_deref().unwrap_or_default());
        self.none_row.set_visible(why.is_some());
        self.again.set_visible(state.aws_error.is_some());

        let text = |row: &adw::EntryRow, typed: &Option<String>, core: &str| {
            let shown = typed.as_deref().unwrap_or(core);
            // Setting the same text again would move the cursor.
            if row.text() != shown {
                row.set_text(shown);
            }
        };
        let in_use = regions_in_use(state, settings);
        text(&self.regions, &draft.regions, &in_use);
        let own = match &draft.regions {
            Some(typed) => !typed.is_empty(),
            None => !settings.regions.is_empty(),
        };
        self.regions
            .set_title(if own { REGION_NAMES } else { FROM_PROFILES });
        self.alarms
            .set_active(draft.alarms.unwrap_or(settings.alarms));
        text(&self.tag, &draft.tag_key, &settings.tag_key);
        text(&self.value, &draft.tag_value, &settings.tag_value);
        // Core's word on the tag it has; what is typed and not saved is not checked yet.
        let line = alarm_line(&settings.tag_key, answer.map(|a| a.round_seconds));
        self.alarm_line
            .set_text(line.as_deref().unwrap_or_default());
        self.alarm_line_row.set_visible(line.is_some());

        self.costs.set_active(draft.costs.unwrap_or(settings.costs));
        let chosen = draft.cost_profiles.as_ref();
        self.show_cost_profiles(chosen.unwrap_or(&settings.cost_profiles), profiles, draft);
        let sign = decimal_sign();
        text(
            &self.from,
            &draft.amount,
            &amount_text(settings.cost_min_usd, sign),
        );
        let wrong = draft
            .amount
            .as_ref()
            .is_some_and(|typed| parse_amount(typed, sign).is_none());
        self.say_amount_problem(wrong);
        let line = answer.map(|a| cost_line(a.cost_per_month_usd, a.next_cost_check, now));
        self.cost_line.set_text(line.as_deref().unwrap_or_default());
    }

    fn say_amount_problem(&self, wrong: bool) {
        self.amount_error_row.set_visible(wrong);
        if wrong {
            self.from.add_css_class("error");
            self.from
                .update_property(&[gtk::accessible::Property::Description(AMOUNT_PROBLEM)]);
        } else {
            self.from.remove_css_class("error");
            self.from
                .reset_property(gtk::AccessibleProperty::Description);
        }
    }

    fn show_profiles(self: &Rc<Self>, profiles: &[AwsProfile], draft: &AwsDraft) {
        let names = || profiles.iter().map(|p| &p.name);
        if !self
            .profile_rows
            .borrow()
            .iter()
            .map(|r| &r.name)
            .eq(names())
        {
            for row in self.profile_rows.take() {
                self.profiles.remove(&row.row);
            }
            for name in names() {
                let row = ProfileRow::new(&self.ctx, name);
                let (weak, of) = (Rc::downgrade(self), name.clone());
                row.switch.connect_active_notify(move |switch| {
                    let Some(card) = weak.upgrade() else { return };
                    card.edit(|draft, state| {
                        if let Some(answer) = &state.aws {
                            let costs = stored(state).cost_profiles;
                            draft.switch(&answer.profiles, &costs, &of, switch.is_active());
                        }
                    });
                });
                self.profiles.add(&row.row);
                self.profile_rows.borrow_mut().push(row);
            }
        }
        // A command of one login is said on the first profile that has it.
        let mut said: Vec<&String> = vec![];
        for (row, profile) in self.profile_rows.borrow().iter().zip(profiles) {
            row.detail.set_text(&profile_lines(profile));
            row.switch.set_active(draft.on(profile));
            let problem = profile.problem.as_ref().map(|p| format!("▲ {p}"));
            set_code(&row.problem, problem.as_deref().unwrap_or_default());
            row.problem.set_visible(problem.is_some());
            let command = profile.command.as_ref().filter(|c| !said.contains(c));
            said.extend(command);
            row.command
                .set_text(command.map(String::as_str).unwrap_or_default());
            row.command_line.set_visible(command.is_some());
        }
    }

    fn show_cost_profiles(
        self: &Rc<Self>,
        chosen: &[String],
        profiles: &[AwsProfile],
        draft: &AwsDraft,
    ) {
        let on = names_on(profiles, draft);
        if !self.cost_rows.borrow().iter().map(|r| &r.0).eq(on.iter()) {
            for (_, row, _) in self.cost_rows.take() {
                self.check_with.remove(&row);
            }
            for name in &on {
                let row = adw::ActionRow::new();
                row.set_use_markup(false);
                row.set_title(name);
                let tick = gtk::CheckButton::new();
                tick.set_widget_name(&format!("sy-aws-cost-{name}"));
                tick.set_valign(gtk::Align::Center);
                tick.update_property(&[gtk::accessible::Property::Label(name)]);
                row.add_prefix(&tick);
                row.set_activatable_widget(Some(&tick));
                let (weak, of) = (Rc::downgrade(self), name.clone());
                tick.connect_toggled(move |tick| {
                    let Some(card) = weak.upgrade() else { return };
                    card.edit(|draft, state| {
                        let Some(answer) = &state.aws else { return };
                        let stored = stored(state).cost_profiles;
                        let on = names_on(&answer.profiles, draft);
                        let chosen = draft.cost_profiles.as_ref().unwrap_or(&stored);
                        let next = tick_cost(chosen, &on, &of, tick.is_active());
                        draft.cost_profiles = Some(next).filter(|n| *n != stored);
                    });
                });
                self.check_with.add_row(&row);
                self.cost_rows.borrow_mut().push((name.clone(), row, tick));
            }
        }
        let rows = cost_rows(chosen, &on);
        for ((_, _, tick), (_, ticked, open)) in self.cost_rows.borrow().iter().zip(&rows) {
            tick.set_active(*ticked);
            tick.set_sensitive(*open);
        }
        let asked: Vec<&str> = rows
            .iter()
            .filter(|row| row.1)
            .map(|row| row.0.as_str())
            .collect();
        let costs = self.costs.is_active();
        let unasked = costs && none_on(chosen, &on);
        if unasked {
            self.check_with.set_subtitle(NONE_ON);
            self.check_with.add_css_class("sy-conn-problem");
        } else {
            self.check_with.set_subtitle(&asked.join(", "));
            self.check_with.remove_css_class("sy-conn-problem");
        }
    }
}

fn stored(state: &AppState) -> AwsSettings {
    let settings = state.settings.as_ref().map(|s| s.aws.clone());
    settings.unwrap_or_default()
}

fn regions_in_use(state: &AppState, settings: &AwsSettings) -> String {
    // An answer from before the save does not take back what was saved.
    let stale = state.aws_is_older_than_the_save() && !settings.regions.is_empty();
    let answer = state.aws.as_ref().filter(|_| !stale);
    answer.map_or(&settings.regions, |a| &a.regions).join(", ")
}

fn entry_of(state: &AppState) -> Option<ConnectorStatus> {
    match &state.connectors {
        Connectors::Loaded(list) => list.iter().find(|c| c.name == Service::Aws.name()).cloned(),
        _ => None,
    }
}

fn names_on(profiles: &[AwsProfile], draft: &AwsDraft) -> Vec<String> {
    profiles
        .iter()
        .filter(|p| draft.on(p))
        .map(|p| p.name.clone())
        .collect()
}
