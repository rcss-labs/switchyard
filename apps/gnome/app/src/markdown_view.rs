//! Markdown from outside as widgets, one per block, so that a table or a line of code scrolls
//! sideways by itself and the words around it keep their width.

use crate::fit::fit_height;
use crate::util::*;
use adw::prelude::*;
use app_core::markdown::{
    blocks, classify_diff_line, opens_from_text, Align, Block, Callout, DiffLine, Item, Kind,
    Marker,
};
use gtk::{glib, pango};
use std::cell::Cell;
use std::rc::Rc;

/// The text laid out. Widget names start with `sy-md-` and are the handle of tests.
pub fn view(markdown: &str) -> gtk::Box {
    let root = column(&blocks(markdown), 0);
    root.add_css_class("sy-md");
    root
}

/// A link of outside text, after a click.
fn open_from_text(uri: &str) {
    if opens_from_text(uri) {
        let _ = gtk::gio::AppInfo::launch_default_for_uri(uri, gtk::gio::AppLaunchContext::NONE);
    }
}

/// How much of a long text one part shows.
const PART_ITEMS: usize = 125;
const PART_ROWS: usize = 80;
/// Cells of a table in one part, and the columns that are drawn at all.
const PART_CELLS: usize = 4_000;
const COLUMNS: usize = 60;
const PART_CHARS: usize = 50_000;

/// Fills `holder` with the first part of `total` things; a button under it brings the next part.
/// `add` adds things from the given one on and says how many are there afterwards.
pub fn in_parts(holder: &gtk::Box, total: usize, add: impl Fn(usize) -> usize + 'static) {
    let shown = Cell::new(add(0));
    if shown.get() >= total {
        return;
    }
    let text = move |shown: usize| format!("Show more ({} left)", total - shown);
    let button = gtk::Button::with_label(&text(shown.get()));
    button.set_widget_name("sy-md-more");
    button.add_css_class("flat");
    button.set_halign(gtk::Align::Start);
    holder.append(&button);
    button.connect_clicked(move |button| {
        shown.set(add(shown.get()));
        if shown.get() < total {
            button.set_label(&text(shown.get()));
        } else if let Some(holder) = button.parent().and_downcast::<gtk::Box>() {
            holder.remove(button);
        }
    });
}

/// Where the part that begins at `from` ends: after `most` things, or `PART_CHARS` of text.
pub fn part_end(sizes: &[usize], from: usize, most: usize) -> usize {
    let mut chars = 0;
    let mut end = from;
    while end < sizes.len() && end - from < most && chars < PART_CHARS {
        chars += sizes[end];
        end += 1;
    }
    end
}

/// Appends before the "Show more" button, which stays last.
pub fn append_part(holder: &gtk::Box, child: &impl IsA<gtk::Widget>) {
    match holder
        .last_child()
        .filter(|last| last.widget_name() == "sy-md-more")
    {
        Some(more) => child.insert_before(holder, Some(&more)),
        None => holder.append(child),
    }
}

fn size(block: &Block) -> usize {
    match &block.kind {
        Kind::Text(text) | Kind::Heading(_, text) => text.len(),
        // Lists, tables and code come in parts of their own.
        Kind::Code { text, .. } => text.len().min(PART_CHARS),
        _ => 1,
    }
}

fn column(blocks: &[Block], depth: usize) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let sizes: Vec<usize> = blocks.iter().map(size).collect();
    let blocks = blocks.to_vec();
    let holder = column.downgrade();
    in_parts(&column, blocks.len(), move |from| {
        let end = part_end(&sizes, from, PART_ITEMS * 4);
        if let Some(holder) = holder.upgrade() {
            for block in &blocks[from..end] {
                append_part(&holder, &widget(block, depth));
            }
        }
        end
    });
    column
}

/// The side a paragraph starts on is its own.
fn directed(widget: &impl IsA<gtk::Widget>, rtl: bool) {
    widget.set_direction(if rtl {
        gtk::TextDirection::Rtl
    } else {
        gtk::TextDirection::Ltr
    });
}

/// A wrapping, selectable label of markup whose links open only after a click.
pub fn prose(markup: &str, rtl: bool) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_markup(markup);
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_selectable(true);
    directed(&label, rtl);
    label.connect_activate_link(|_, uri| {
        open_from_text(uri);
        glib::Propagation::Stop
    });
    label
}

fn widget(block: &Block, depth: usize) -> gtk::Widget {
    match &block.kind {
        Kind::Text(markup) => {
            let label = prose(markup, block.rtl);
            label.set_widget_name("sy-md-text");
            label.upcast()
        }
        Kind::Heading(level, markup) => {
            let label = prose(markup, block.rtl);
            label.set_widget_name("sy-md-heading");
            label.add_css_class(&format!("sy-h{}", (*level).clamp(1, 4)));
            label.upcast()
        }
        Kind::Code { language, text } => code(language, text).upcast(),
        Kind::Quote(callout, inner) => quote(*callout, inner, block.rtl, depth).upcast(),
        Kind::List(items) => list(items, depth).upcast(),
        Kind::Table { aligns, rows } => table(aligns, rows, block.rtl).upcast(),
        Kind::Rule => gtk::Separator::new(gtk::Orientation::Horizontal).upcast(),
    }
}

/// Sideways scrolling for what must not wrap; the wheel still scrolls the page.
fn sideways(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_child(Some(child));
    // Vertically `External`, not `Never`: the height comes from `fit_height`, and nothing is left to
    // scroll, so the wheel goes on to the page.
    scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::External);
    // A scrollbar over the last line would hide it.
    scroll.set_overlay_scrolling(false);
    if let Some(viewport) = scroll.child().and_downcast::<gtk::Viewport>() {
        viewport.set_scroll_to_focus(false);
    }
    scroll
}

/// A scrolled window asks for the height its child has at its narrowest, which for a table of
/// wrapping cells is far too much. This asks for the height at the width there really is.
fn fitted(scroll: gtk::ScrolledWindow) -> gtk::Box {
    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    holder.append(&scroll);
    holder.set_layout_manager(Some(fit_height()));
    holder
}

fn code(language: &str, text: &str) -> gtk::Box {
    let boxed = gtk::Box::new(gtk::Orientation::Vertical, 0);
    boxed.set_widget_name("sy-md-code");
    boxed.add_css_class("sy-code");
    directed(&boxed, false);
    if !language.is_empty() {
        let name = dim_label(language);
        name.add_css_class("sy-code-language");
        boxed.append(&name);
    }
    let parts = Rc::new(code_parts(text));
    let diff = language == "diff";
    let holder = boxed.downgrade();
    in_parts(&boxed, parts.len(), move |from| {
        let Some(holder) = holder.upgrade() else {
            return from + 1;
        };
        let label = gtk::Label::new(None);
        if diff {
            label.set_markup(&diff_markup(&parts[from]));
        } else {
            label.set_text(&parts[from]);
        }
        label.set_xalign(0.0);
        label.set_selectable(true);
        label.add_css_class("sy-mono");
        label.add_css_class("sy-code-text");
        directed(&label, false);
        append_part(&holder, &fitted(sideways(&label)));
        from + 1
    });
    boxed
}

/// A long block of code in pieces that end with a line, where there is one.
fn code_parts(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text;
    while rest.len() > PART_CHARS {
        let mut cut = PART_CHARS;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        match rest[..cut].rfind('\n') {
            Some(line) if line > 0 => {
                parts.push(rest[..line].to_string());
                rest = &rest[line + 1..];
            }
            _ => {
                parts.push(rest[..cut].to_string());
                rest = &rest[cut..];
            }
        }
    }
    parts.push(rest.to_string());
    parts
}

fn diff_markup(text: &str) -> String {
    text.lines()
        .map(|line| {
            let escaped = app_core::markdown::escape(line);
            // Mid tones that read on a light and on a dark box.
            match classify_diff_line(line) {
                DiffLine::Added => format!("<span foreground=\"#26a269\">{escaped}</span>"),
                DiffLine::Removed => format!("<span foreground=\"#e01b24\">{escaped}</span>"),
                _ => escaped,
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn quote(callout: Option<Callout>, inner: &[Block], rtl: bool, depth: usize) -> gtk::Box {
    let boxed = column(inner, depth);
    boxed.set_spacing(6);
    boxed.set_widget_name("sy-md-quote");
    boxed.add_css_class("sy-quote");
    directed(&boxed, rtl);
    if let Some(callout) = callout {
        let (word, css, icon) = match callout {
            Callout::Info => ("Info", "sy-info", "dialog-information-symbolic"),
            Callout::Note => ("Note", "sy-note", "dialog-information-symbolic"),
            Callout::Warning => ("Warning", "sy-warning", "dialog-warning-symbolic"),
            Callout::Success => ("Success", "sy-success", "emblem-ok-symbolic"),
            Callout::Error => ("Error", "sy-error", "dialog-error-symbolic"),
        };
        boxed.add_css_class("sy-callout");
        boxed.add_css_class(css);
        let title = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        title.add_css_class("sy-callout-title");
        directed(&title, rtl);
        title.append(&gtk::Image::from_icon_name(icon));
        title.append(&label(word));
        boxed.prepend(&title);
    }
    boxed
}

fn list(items: &[Item], depth: usize) -> gtk::Box {
    let column_box = gtk::Box::new(gtk::Orientation::Vertical, 5);
    column_box.set_widget_name("sy-md-list");
    let widest = items
        .iter()
        .filter_map(|i| match i.marker {
            Marker::Number(n) => Some(n.to_string().len()),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    let items = items.to_vec();
    let holder = column_box.downgrade();
    in_parts(&column_box, items.len(), move |from| {
        let end = items.len().min(from + PART_ITEMS);
        if let Some(holder) = holder.upgrade() {
            for item in &items[from..end] {
                append_part(&holder, &list_row(item, widest, depth));
            }
        }
        end
    });
    column_box
}

fn list_row(item: &Item, widest: usize, depth: usize) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    directed(&row, item.rtl);
    let marker: gtk::Widget = match item.marker {
        Marker::Bullet => {
            let dot = label(if depth == 0 { "\u{2022}" } else { "\u{25E6}" });
            dot.set_width_chars(2);
            dot.set_xalign(0.5);
            dot.add_css_class("dim-label");
            dot.upcast()
        }
        Marker::Number(n) => {
            let number = label(&format!("{n}."));
            number.set_width_chars(widest as i32 + 1);
            number.set_xalign(1.0);
            number.add_css_class("dim-label");
            number.add_css_class("numeric");
            directed(&number, item.rtl);
            number.upcast()
        }
        Marker::Task(done) => {
            // Drawn, not a glyph: fonts disagree about the size of a ballot box.
            let tick = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            tick.add_css_class("sy-task");
            if done {
                tick.add_css_class("done");
                let mark = gtk::Image::from_icon_name("object-select-symbolic");
                mark.set_pixel_size(11);
                mark.set_hexpand(true);
                tick.append(&mark);
            }
            tick.set_hexpand(false);
            tick.set_halign(gtk::Align::Center);
            tick.set_tooltip_text(Some(if done { "Done" } else { "Not done" }));
            tick.upcast()
        }
    };
    marker.set_valign(gtk::Align::Start);
    row.append(&marker);
    let content = column(&item.blocks, depth + 1);
    content.set_spacing(5);
    content.set_hexpand(true);
    row.append(&content);
    row
}

fn table(aligns: &[Align], rows: &[Vec<String>], rtl: bool) -> gtk::Box {
    let grid = gtk::Grid::new();
    directed(&grid, rtl);
    grid.add_css_class("sy-table-grid");
    let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
    frame.set_widget_name("sy-md-table");
    frame.add_css_class("sy-table-frame");
    frame.append(&fitted(sideways(&grid)));
    let (rows, aligns) = (rows.to_vec(), aligns.to_vec());
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width > COLUMNS {
        let more = dim_label(&format!("+{} columns", width - COLUMNS));
        more.set_xalign(0.0);
        frame.append(&more);
    }
    let most = PART_ROWS.min(PART_CELLS / width.clamp(1, COLUMNS));
    let sizes: Vec<usize> = rows
        .iter()
        .skip(1)
        .map(|row| row.iter().take(COLUMNS).map(String::len).sum())
        .collect();
    // The header is not one of the rows that are counted.
    in_parts(&frame, rows.len().saturating_sub(1), move |from| {
        let end = part_end(&sizes, from, most);
        let first = if from == 0 { 0 } else { from + 1 };
        for (r, row) in rows.iter().enumerate().take(end + 1).skip(first) {
            for (c, markup) in row.iter().take(COLUMNS).enumerate() {
                let cell = prose(markup, rtl);
                // Words stay whole: a table that does not fit scrolls.
                cell.set_wrap_mode(pango::WrapMode::Word);
                cell.set_max_width_chars(36);
                cell.set_hexpand(true);
                let (x, justify) = match aligns.get(c) {
                    Some(Align::Center) => (0.5, gtk::Justification::Center),
                    Some(Align::End) => (1.0, gtk::Justification::Right),
                    _ => (0.0, gtk::Justification::Left),
                };
                cell.set_xalign(x);
                cell.set_justify(justify);
                cell.set_yalign(0.0);
                cell.add_css_class("sy-cell");
                if r == 0 {
                    cell.add_css_class("sy-head");
                }
                grid.attach(&cell, c as i32, r as i32, 1, 1);
            }
        }
        end
    });
    frame
}
