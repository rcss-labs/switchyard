//! The AWS card of Settings. The words and what is saved are in `app_core::aws`. Every name of a
//! profile comes from the owner's AWS configuration and is shown as plain text.

use crate::connectors::{plain, set_code, show_command, CardView, RUN};
use crate::ctx::{on_main, signature, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::aws::*;
use app_core::connectors::Service;
use app_core::state::{AppState, Connectors};
use app_core::{RpcError, RpcResult};
use gtk::glib;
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
    cost_line_row: adw::PreferencesRow,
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
    copy: gtk::Button,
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
        let command = plain("");
        command.set_selectable(true);
        command.set_widget_name(&format!("sy-aws-command-{name}"));
        let copy = gtk::Button::with_label(COPY_COMMAND);
        copy.set_widget_name(&format!("sy-aws-copy-of-{name}"));
        let (ctx, said) = (ctx.clone(), command.clone());
        copy.connect_clicked(move |button| {
            let said = said.text();
            button
                .clipboard()
                .set_text(said.strip_prefix(RUN).unwrap_or(&said));
            ctx.toast("Command copied");
        });
        let command_line = beside_or_below(&command, &copy);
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
            copy,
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

/// An entry row puts its suffixes after its pencil, which would then not line up with the pencils
/// of the other rows.
fn before_the_pencil(row: &adw::EntryRow, label: &gtk::Label) {
    fn pencil(widget: &gtk::Widget) -> Option<gtk::Widget> {
        let image = widget.downcast_ref::<gtk::Image>();
        if image.is_some_and(|i| i.icon_name().as_deref() == Some("document-edit-symbolic")) {
            return Some(widget.clone());
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            if let Some(found) = pencil(&widget) {
                return Some(found);
            }
            child = widget.next_sibling();
        }
        None
    }
    let Some(pencil) = pencil(row.upcast_ref()) else {
        return;
    };
    if let Some(parent) = pencil.parent().and_downcast::<gtk::Box>() {
        let suffixes = label.parent();
        label.unparent();
        label.insert_before(&parent, Some(&pencil));
        // Empty now, it would still keep its distance from the pencil.
        if let Some(suffixes) = suffixes {
            suffixes.set_visible(false);
        }
    }
}

/// The command with the button beside it, or below it where both do not fit on one line.
fn beside_or_below(command: &gtk::Label, button: &gtk::Button) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    line.set_layout_manager(Some(gtk::glib::Object::new::<below::BesideOrBelow>()));
    line.append(command);
    line.append(button);
    line
}

/// Rows one under another whose heights depend on the width, and which says so while it is still
/// empty: GTK keeps that answer for a box that gets its rows before it has a size, and a box
/// that once said its height is the same at every width is drawn over by what is under it.
mod column {
    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;

    fn shown(rows: &gtk::Widget) -> impl Iterator<Item = gtk::Widget> {
        std::iter::successors(rows.first_child(), |row| row.next_sibling())
            .filter(|row| row.should_layout())
    }

    #[derive(Default)]
    pub struct Imp;

    #[glib::object_subclass]
    impl ObjectSubclass for Imp {
        const NAME: &'static str = "SyColumn";
        type Type = Column;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Imp {}

    impl LayoutManagerImpl for Imp {
        fn request_mode(&self, _rows: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            rows: &gtk::Widget,
            orientation: gtk::Orientation,
            width: i32,
        ) -> (i32, i32, i32, i32) {
            let across = orientation == gtk::Orientation::Horizontal;
            let width = if across { -1 } else { width };
            let (mut least, mut natural) = (0, 0);
            for row in shown(rows) {
                let size = row.measure(orientation, width);
                if across {
                    (least, natural) = (least.max(size.0), natural.max(size.1));
                } else {
                    (least, natural) = (least + size.0, natural + size.1);
                }
            }
            (least, natural, -1, -1)
        }

        fn allocate(&self, rows: &gtk::Widget, width: i32, _height: i32, _baseline: i32) {
            let mut y = 0;
            for row in shown(rows) {
                let height = row.measure(gtk::Orientation::Vertical, width).1;
                row.size_allocate(&gtk::Allocation::new(0, y, width, height), -1);
                y += height;
            }
        }
    }

    glib::wrapper! {
        pub struct Column(ObjectSubclass<Imp>) @extends gtk::LayoutManager;
    }
}

/// See [`column`].
pub fn wraps_like_a_column(rows: &gtk::Box) {
    rows.set_layout_manager(Some(glib::Object::new::<column::Column>()));
}

/// A layout of two: the second beside the first, or below it where they do not fit.
mod below {
    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;

    const GAP: i32 = 8;

    fn parts(line: &gtk::Widget) -> Option<(gtk::Widget, gtk::Widget)> {
        Some((line.first_child()?, line.last_child()?))
    }

    /// The width the second takes, and whether the first stands on one line beside it.
    fn fits(first: &gtk::Widget, second: &gtk::Widget, width: i32) -> (i32, bool) {
        let side = second.measure(gtk::Orientation::Horizontal, -1).1;
        let said = first.measure(gtk::Orientation::Horizontal, -1).1;
        (side, width < 0 || said + GAP + side <= width)
    }

    #[derive(Default)]
    pub struct Imp;

    #[glib::object_subclass]
    impl ObjectSubclass for Imp {
        const NAME: &'static str = "SyBesideOrBelow";
        type Type = BesideOrBelow;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Imp {}

    impl LayoutManagerImpl for Imp {
        fn request_mode(&self, _line: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            line: &gtk::Widget,
            orientation: gtk::Orientation,
            width: i32,
        ) -> (i32, i32, i32, i32) {
            let Some((first, second)) = parts(line) else {
                return (0, 0, -1, -1);
            };
            if orientation == gtk::Orientation::Horizontal {
                let (said, side) = (
                    first.measure(orientation, -1),
                    second.measure(orientation, -1),
                );
                return (said.0.max(side.0), said.1 + GAP + side.1, -1, -1);
            }
            let (side, beside) = fits(&first, &second, width);
            let left = match width {
                w if w < 0 => -1,
                w if beside => w - side - GAP,
                w => w,
            };
            let said = first.measure(orientation, left).1;
            let under = second.measure(orientation, -1).1;
            let height = if beside {
                said.max(under)
            } else {
                said + GAP + under
            };
            (height, height, -1, -1)
        }

        fn allocate(&self, line: &gtk::Widget, width: i32, height: i32, _baseline: i32) {
            let Some((first, second)) = parts(line) else {
                return;
            };
            let (side, beside) = fits(&first, &second, width);
            let tall = second.measure(gtk::Orientation::Vertical, -1).1;
            let at = gtk::Allocation::new;
            if beside {
                first.size_allocate(&at(0, 0, width - side - GAP, height), -1);
                second.size_allocate(&at(width - side, (height - tall) / 2, side, tall), -1);
            } else {
                first.size_allocate(&at(0, 0, width, height - GAP - tall), -1);
                second.size_allocate(&at(0, height - tall, side.min(width), tall), -1);
            }
        }
    }

    glib::wrapper! {
        pub struct BesideOrBelow(ObjectSubclass<Imp>) @extends gtk::LayoutManager;
    }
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
        root.append(&note(ONLY_SSO, "sy-aws-only-sso"));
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
        before_the_pencil(&value, &any);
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
            cost_line_row,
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
            draft.prune(&stored, &in_use, decimal_sign());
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
            // A field that only says nothing new, such as cleared Regions, shows what is in use.
            self.draft.borrow_mut().nothing_to_send(&sent);
            self.refresh(&self.ctx.controller.snapshot());
            return done(Ok(()));
        }
        self.draft.borrow_mut().send();
        let (card, controller) = (self.clone(), self.ctx.controller.clone());
        on_main(
            move |answer| controller.save_aws(changes, answer),
            move |result: RpcResult<()>| {
                if result.is_ok() {
                    card.draft.borrow_mut().saved(&sent);
                    card.status.clear_save_failure();
                } else {
                    card.failed_save();
                }
                card.refresh(&card.ctx.controller.snapshot());
                done(result);
            },
        );
    }

    /// What was not stored stays in the draft; what says what is stored does not.
    fn failed_save(&self) {
        let state = self.ctx.controller.snapshot();
        let profiles = state.aws.as_ref().map(|a| a.profiles.as_slice());
        let mut draft = self.draft.borrow_mut();
        draft.failed(profiles.unwrap_or_default());
        let settings = stored(&state);
        let in_use = regions_in_use(&state, &settings);
        draft.prune(&settings, &in_use, decimal_sign());
    }

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        if !state.aws_is_older_than_the_save() {
            self.draft.borrow_mut().answered();
        }
        let none = state.aws.as_ref().is_some_and(|a| a.profiles.is_empty());
        self.status.set_no_connect(none);
        let said = state.aws.iter().flat_map(|a| &a.profiles);
        self.status
            .set_said_commands(said.filter_map(|p| p.command.clone()).collect());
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
        let named = !own && !profiles.is_empty();
        self.regions
            .set_title(if named { FROM_PROFILES } else { REGION_NAMES });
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
        self.cost_line_row.set_visible(line.is_some());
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
            show_command(&row.command, command.map(String::as_str));
            if let Some(command) = command {
                let spoken = format!("{COPY_COMMAND}: {command}");
                row.copy
                    .update_property(&[gtk::accessible::Property::Label(&spoken)]);
            }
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
                        draft.cost_profiles = Some(next);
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
