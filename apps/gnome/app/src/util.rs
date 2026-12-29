//! Small widget helpers shared by the views.

use adw::prelude::*;
use gtk::glib;
use gtk::subclass::prelude::ObjectSubclassIsExt;

/// The start of a text from outside: a line of megabytes would be laid out whole, also where
/// it is cut with "...".
pub fn cut(text: &str, most: usize) -> std::borrow::Cow<'_, str> {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}\u{2026}", &text[..at]).into(),
        None => text.into(),
    }
}

pub fn label(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l
}

pub fn dim_label(text: &str) -> gtk::Label {
    let l = label(text);
    l.add_css_class("dim-label");
    l
}

/// A small rounded badge such as the agent kind or the state.
pub fn chip(text: &str, css: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("sy-chip");
    if !css.is_empty() {
        l.add_css_class(css);
    }
    l.set_valign(gtk::Align::Center);
    l
}

pub fn clear_box(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

pub fn clear_list(list: &gtk::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}

pub fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let s = gtk::ScrolledWindow::new();
    s.set_child(Some(child));
    s.set_vexpand(true);
    s.set_hexpand(true);
    s.set_hscrollbar_policy(gtk::PolicyType::Never);
    s
}

/// Centered, width-limited column used by every form-like page.
pub fn clamped(child: &impl IsA<gtk::Widget>, max: i32) -> adw::Clamp {
    let c = adw::Clamp::new();
    c.set_maximum_size(max);
    c.set_tightening_threshold(max - 100);
    c.set_child(Some(child));
    c.set_margin_top(12);
    c.set_margin_bottom(18);
    c.set_margin_start(12);
    c.set_margin_end(12);
    c
}

pub fn open_uri(uri: &str) {
    try_open_uri(uri);
}

/// False when nothing was started for it.
pub fn try_open_uri(uri: &str) -> bool {
    app_core::viewmodel::has_web_scheme(uri) && launch(uri)
}

#[cfg(not(test))]
fn launch(uri: &str) -> bool {
    gtk::gio::AppInfo::launch_default_for_uri(uri, gtk::gio::AppLaunchContext::NONE).is_ok()
}

#[cfg(test)]
use browser::launch;

/// The tests start no browser: they read what would have been opened.
#[cfg(test)]
pub mod browser {
    use std::cell::{Cell, RefCell};

    thread_local! {
        pub static OPENED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        pub static BROKEN: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn launch(uri: &str) -> bool {
        OPENED.with_borrow_mut(|opened| opened.push(uri.to_string()));
        !BROKEN.get()
    }
}

/// Reads the text of a TextView.
pub fn text_of(view: &gtk::TextView) -> String {
    let buffer = view.buffer();
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), false)
        .to_string()
}

pub fn set_text(view: &gtk::TextView, text: &str) {
    view.buffer().set_text(text);
}

pub fn string_list(items: &[&str]) -> gtk::StringList {
    gtk::StringList::new(items)
}

pub fn combo_row(title: &str, items: &[&str], selected: u32) -> adw::ComboRow {
    let row = adw::ComboRow::new();
    row.set_title(title);
    row.set_model(Some(&string_list(items)));
    row.set_selected(selected);
    row
}

pub fn selected_string(row: &adw::ComboRow) -> Option<String> {
    row.selected_item()
        .and_then(|o| o.downcast::<gtk::StringObject>().ok())
        .map(|s| s.string().to_string())
}

pub fn entry_row(title: &str, text: &str) -> adw::EntryRow {
    let row = adw::EntryRow::new();
    row.set_title(title);
    row.set_text(text);
    row
}

/// Folder picker button for an entry row.
pub fn add_folder_button(row: &adw::EntryRow, parent: &impl IsA<gtk::Widget>) {
    let button = icon_button("folder-open-symbolic", "Choose a folder");
    let entry = row.clone();
    let parent = parent.clone().upcast::<gtk::Widget>();
    button.connect_clicked(move |_| {
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Choose a folder");
        let entry = entry.clone();
        let window = parent.root().and_then(|r| r.downcast::<gtk::Window>().ok());
        dialog.select_folder(
            window.as_ref(),
            gtk::gio::Cancellable::NONE,
            move |result| {
                if let Ok(file) = result {
                    if let Some(path) = file.path() {
                        entry.set_text(&path.to_string_lossy());
                    }
                }
            },
        );
    });
    row.add_suffix(&button);
}

pub fn spinner_page(text: &str) -> adw::StatusPage {
    let page = adw::StatusPage::new();
    page.set_title(text);
    let spinner = gtk::Spinner::new();
    spinner.set_spinning(true);
    spinner.set_width_request(32);
    spinner.set_height_request(32);
    page.set_child(Some(&spinner));
    page
}

pub fn pill_button(text: &str, suggested: bool) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.add_css_class("pill");
    if suggested {
        b.add_css_class("suggested-action");
    }
    b
}

/// An AdwDialog with a header bar, scrolled content and a primary action.
pub struct FormDialog {
    pub dialog: adw::Dialog,
    pub primary: gtk::Button,
    pub error: gtk::Label,
    pub cancel: gtk::Button,
}

pub fn form_dialog(
    title: &str,
    primary_label: &str,
    content: &impl IsA<gtk::Widget>,
    width: i32,
    height: i32,
) -> FormDialog {
    let dialog = adw::Dialog::new();
    dialog.set_title(title);
    dialog.set_content_width(width);
    dialog.set_content_height(height);
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_start_title_buttons(false);
    header.set_show_end_title_buttons(false);
    let cancel = gtk::Button::with_label("Cancel");
    let d = dialog.clone();
    cancel.connect_clicked(move |_| {
        d.close();
    });
    header.pack_start(&cancel);
    let primary = gtk::Button::with_label(primary_label);
    primary.add_css_class("suggested-action");
    header.pack_end(&primary);
    toolbar.add_top_bar(&header);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    // The normal page margin, so headings and descriptions do not touch the dialog edge.
    body.set_margin_start(18);
    body.set_margin_end(18);
    body.set_margin_top(12);
    body.set_margin_bottom(18);
    body.append(content);
    let error = gtk::Label::new(None);
    error.set_wrap(true);
    error.set_xalign(0.0);
    error.add_css_class("error");
    error.set_visible(false);
    body.append(&error);
    toolbar.set_content(Some(&scrolled(&body)));
    dialog.set_child(Some(&toolbar));
    dialog.set_default_widget(Some(&primary));
    FormDialog {
        dialog,
        primary,
        error,
        cancel,
    }
}

pub fn pref_page_box() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 18);
    b.set_margin_top(6);
    b
}

pub fn group(title: &str, description: &str) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::new();
    if !title.is_empty() {
        g.set_title(title);
    }
    if !description.is_empty() {
        g.set_description(Some(description));
    }
    g
}

/// Runs `argv` without a shell and reports success or the first line of its error output.
pub fn run_argv(argv: &[&str], done: impl FnOnce(Result<(), String>) + 'static) {
    let flags = gtk::gio::SubprocessFlags::STDERR_PIPE | gtk::gio::SubprocessFlags::STDOUT_SILENCE;
    let os: Vec<&std::ffi::OsStr> = argv.iter().map(std::ffi::OsStr::new).collect();
    match gtk::gio::Subprocess::newv(&os, flags) {
        Err(e) => done(Err(e.to_string())),
        Ok(process) => {
            glib::spawn_future_local(async move {
                let result = process.communicate_utf8_future(None::<String>).await;
                match result {
                    Ok((_, stderr)) => {
                        if process.is_successful() {
                            done(Ok(()))
                        } else {
                            let first = stderr
                                .map(|s| s.to_string())
                                .unwrap_or_default()
                                .lines()
                                .next()
                                .unwrap_or("The command failed.")
                                .to_string();
                            done(Err(first))
                        }
                    }
                    Err(e) => done(Err(e.to_string())),
                }
            });
        }
    }
}

/// A flat icon button with a tooltip and the same text as its accessible name.
pub fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.add_css_class("flat");
    button.set_valign(gtk::Align::Center);
    button.set_tooltip_text(Some(tooltip));
    button.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    button
}

/// How this computer opens a folder: Visual Studio Code when it is installed, else the file manager.
pub enum FolderOpener {
    /// A desktop entry of VS Code, started with the folder as its file.
    Desktop(gtk::gio::DesktopAppInfo),
    /// `code` on PATH, started with an argument list.
    Command(std::path::PathBuf),
    FileManager,
}

const VS_CODE_DESKTOP_IDS: [&str; 3] = [
    "code.desktop",
    "code_code.desktop",
    "com.visualstudio.code.desktop",
];

impl FolderOpener {
    pub fn detect() -> FolderOpener {
        if let Some(info) = VS_CODE_DESKTOP_IDS
            .iter()
            .find_map(|id| gtk::gio::DesktopAppInfo::new(id))
        {
            return FolderOpener::Desktop(info);
        }
        match glib::find_program_in_path("code") {
            Some(path) => FolderOpener::Command(path),
            None => FolderOpener::FileManager,
        }
    }

    pub fn tool(&self) -> app_core::viewmodel::FolderTool {
        match self {
            FolderOpener::FileManager => app_core::viewmodel::FolderTool::FileManager,
            _ => app_core::viewmodel::FolderTool::VsCode,
        }
    }

    pub fn open(&self, folder: &std::path::Path, window: Option<&gtk::Window>) {
        let file = gtk::gio::File::for_path(folder);
        match self {
            FolderOpener::Desktop(info) => {
                let _ = info.launch(&[file], gtk::gio::AppLaunchContext::NONE);
            }
            FolderOpener::Command(program) => {
                let _ = std::process::Command::new(program)
                    .arg(folder)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
            }
            FolderOpener::FileManager => {
                gtk::FileLauncher::new(Some(&file)).launch(
                    window,
                    gtk::gio::Cancellable::NONE,
                    |_| {},
                );
            }
        }
    }
}

/// Linked toggle buttons of which exactly one is on, for a short list of choices ("7 days", "30 days").
pub fn segmented(labels: &[&str], active: usize, on_change: impl Fn(usize) + 'static) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.add_css_class("linked");
    let on_change = std::rc::Rc::new(on_change);
    let mut first: Option<gtk::ToggleButton> = None;
    for (index, text) in labels.iter().enumerate() {
        let button = gtk::ToggleButton::with_label(text);
        match &first {
            Some(group) => button.set_group(Some(group)),
            None => first = Some(button.clone()),
        }
        button.set_active(index == active);
        let on_change = on_change.clone();
        button.connect_toggled(move |b| {
            if b.is_active() {
                on_change(index);
            }
        });
        row.append(&button);
    }
    row
}

/// A titled card: a heading with an optional widget at its right edge, then the content.
pub fn panel(
    title: &str,
    trailing: Option<&gtk::Widget>,
    content: &impl IsA<gtk::Widget>,
) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 10);
    card.add_css_class("card");
    card.add_css_class("sy-panel");
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let heading = label(title);
    heading.add_css_class("heading");
    heading.set_hexpand(true);
    heading.set_wrap(true);
    head.append(&heading);
    if let Some(trailing) = trailing {
        head.append(trailing);
    }
    card.append(&head);
    card.append(content);
    card
}

/// Two columns side by side from `min_width` pixels of this widget's own width on, one below the other
/// before. `side_width` is the width of the second column in the wide layout.
pub fn two_columns(
    main: &impl IsA<gtk::Widget>,
    side: &impl IsA<gtk::Widget>,
    min_width: f64,
    side_width: i32,
) -> adw::BreakpointBin {
    let (outer, breakpoint) = two_columns_box(main, side, min_width, side_width);
    breakpoint_bin(&outer, breakpoint)
}

/// The bin a breakpoint needs. A scroller inside such a bin scrolls; a bin inside a scroller keeps the
/// scroller from scrolling.
pub fn breakpoint_bin(
    child: &impl IsA<gtk::Widget>,
    breakpoint: adw::Breakpoint,
) -> adw::BreakpointBin {
    let bin = adw::BreakpointBin::new();
    bin.set_width_request(280);
    bin.set_height_request(120);
    bin.set_child(Some(child));
    bin.add_breakpoint(breakpoint);
    bin
}

/// The columns of `two_columns` without the bin: the plain outer box, and the breakpoint for a bin that
/// the caller puts around it, where `min_width` is that bin's width.
pub fn two_columns_box(
    main: &impl IsA<gtk::Widget>,
    side: &impl IsA<gtk::Widget>,
    min_width: f64,
    side_width: i32,
) -> (gtk::Box, adw::Breakpoint) {
    // The side column is clamped, so it keeps its width however wide its text could grow.
    let side_wrap = adw::Clamp::new();
    side_wrap.set_maximum_size(100_000);
    side_wrap.set_tightening_threshold(100_000);
    side_wrap.set_child(Some(side));
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 16);
    main.set_hexpand(true);
    outer.append(main);
    outer.append(&side_wrap);
    let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MinWidth,
        min_width,
        adw::LengthUnit::Px,
    ));
    breakpoint.add_setter(
        &outer,
        "orientation",
        Some(&gtk::Orientation::Horizontal.to_value()),
    );
    breakpoint.add_setter(&side_wrap, "maximum-size", Some(&side_width.to_value()));
    breakpoint.add_setter(
        &side_wrap,
        "tightening-threshold",
        Some(&side_width.to_value()),
    );
    breakpoint.add_setter(&side_wrap, "hexpand", Some(&false.to_value()));
    (outer, breakpoint)
}

/// A small dot in a tool's colour, for legends.
pub fn swatch(css: &str) -> gtk::Box {
    let dot = gtk::Box::new(gtk::Orientation::Vertical, 0);
    dot.add_css_class("sy-swatch");
    dot.add_css_class(css);
    dot.set_valign(gtk::Align::Center);
    dot
}

/// Children side by side, continued on the next line when the width ends.
/// The name of the widget inside `container` that has the keyboard.
pub fn focused_name(container: &impl IsA<gtk::Widget>) -> Option<glib::GString> {
    let focus = container.root().and_then(|root| root.focus())?;
    focus.is_ancestor(container).then(|| focus.widget_name())
}

pub fn find_named(container: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    let mut child = container.first_child();
    while let Some(widget) = child {
        if widget.widget_name() == name {
            return Some(widget);
        }
        if let Some(found) = find_named(&widget, name) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

pub fn wrap_box(column_spacing: i32, row_spacing: i32) -> gtk::Box {
    let layout = glib::Object::new::<wrap::WrapLayout>();
    layout.imp().spacing.set((column_spacing, row_spacing));
    let wrap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    wrap.set_layout_manager(Some(layout));
    wrap
}

/// GTK 4.14 and libadwaita 1.5 have no box that wraps with children at their own width.
mod wrap {
    use super::{flow, shown_children};
    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use std::cell::Cell;

    #[derive(Default)]
    pub struct Imp {
        /// Between children, and between lines.
        pub spacing: Cell<(i32, i32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Imp {
        const NAME: &'static str = "SyWrapLayout";
        type Type = WrapLayout;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Imp {}

    impl LayoutManagerImpl for Imp {
        fn request_mode(&self, _: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            widget: &gtk::Widget,
            orientation: gtk::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let (across, down) = self.spacing.get();
            if orientation == gtk::Orientation::Vertical {
                let width = if for_size < 0 { i32::MAX } else { for_size };
                let height = flow(widget, width, across, down, false);
                return (height, height, -1, -1);
            }
            let (mut widest, mut all) = (0, 0);
            for child in shown_children(widget) {
                let (min, natural, ..) = child.measure(gtk::Orientation::Horizontal, -1);
                widest = widest.max(min);
                all += natural + if all > 0 { across } else { 0 };
            }
            (widest, all.max(widest), -1, -1)
        }

        fn allocate(&self, widget: &gtk::Widget, width: i32, _height: i32, _baseline: i32) {
            let (across, down) = self.spacing.get();
            flow(widget, width, across, down, true);
        }
    }

    glib::wrapper! {
        pub struct WrapLayout(ObjectSubclass<Imp>) @extends gtk::LayoutManager;
    }
}

fn shown_children(widget: &gtk::Widget) -> impl Iterator<Item = gtk::Widget> {
    std::iter::successors(widget.first_child(), |w| w.next_sibling()).filter(|w| w.should_layout())
}

/// Lays the children out in lines of `width`, and says how high that is.
fn flow(widget: &gtk::Widget, width: i32, across: i32, down: i32, place: bool) -> i32 {
    let rtl = widget.direction() == gtk::TextDirection::Rtl;
    let (mut x, mut y, mut line) = (0_i32, 0, 0);
    for child in shown_children(widget) {
        let (min, natural, ..) = child.measure(gtk::Orientation::Horizontal, -1);
        let w = natural.min(width).max(min);
        let (h, ..) = child.measure(gtk::Orientation::Vertical, w);
        if x > 0 && x.saturating_add(w) > width {
            x = 0;
            y += line + down;
            line = 0;
        }
        if place {
            let left = if rtl { width - x - w } else { x };
            child.size_allocate(&gtk::Allocation::new(left, y, w, h), -1);
        }
        x += w + across;
        line = line.max(h);
    }
    y + line
}

/// Brings `store` to `rows`, replacing only what changed, so a list stays where it was scrolled.
pub fn splice_rows<T: PartialEq + 'static>(store: &gtk::gio::ListStore, rows: Vec<T>) {
    let old = store.n_items() as usize;
    let same = |at: usize, row: &T| {
        store
            .item(at as u32)
            .and_downcast::<glib::BoxedAnyObject>()
            .is_some_and(|o| *o.borrow::<T>() == *row)
    };
    let shorter = old.min(rows.len());
    let before = (0..shorter).take_while(|&i| same(i, &rows[i])).count();
    let after = (0..shorter - before)
        .take_while(|&i| same(old - 1 - i, &rows[rows.len() - 1 - i]))
        .count();
    if old == rows.len() {
        // Each row that changed, alone: an equal one between two of them keeps its widget.
        let mut rows = rows.into_iter().enumerate().skip(before).peekable();
        while let Some((at, row)) = rows.next() {
            if same(at, &row) {
                continue;
            }
            let mut new = vec![glib::BoxedAnyObject::new(row)];
            while let Some((_, row)) = rows.next_if(|(at, row)| !same(*at, row)) {
                new.push(glib::BoxedAnyObject::new(row));
            }
            store.splice(at as u32, new.len() as u32, &new);
        }
        return;
    }
    let take = rows.len() - before - after;
    let new: Vec<glib::BoxedAnyObject> = rows
        .into_iter()
        .skip(before)
        .take(take)
        .map(glib::BoxedAnyObject::new)
        .collect();
    store.splice(before as u32, (old - before - after) as u32, &new);
}

#[cfg(test)]
mod splice_tests {
    use super::*;

    /// A row that is built again loses what it was scrolled to and what was selected in it.
    #[test]
    fn a_row_between_two_that_changed_is_left_as_it_is() {
        let store = gtk::gio::ListStore::new::<gtk::glib::BoxedAnyObject>();
        splice_rows(&store, vec!["a 1s", "log", "b 1s", "end"]);
        let log = store.item(1);
        splice_rows(&store, vec!["a 2s", "log", "b 2s", "end"]);
        assert_eq!(store.item(1), log);
        assert_eq!(store.n_items(), 4);
        splice_rows(&store, vec!["new", "a 2s", "log", "b 2s", "end"]);
        assert_eq!(store.item(2), log);
    }
}
