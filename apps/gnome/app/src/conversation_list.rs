//! A conversation as a list whose rows are made on demand: what "Search old work" reads at its
//! matches, and what the tab of a paused engine shows.

use crate::util::*;
use adw::prelude::*;
use app_core::engine_switch::Fold;
use app_core::markdown::is_rtl;
use app_core::pulls::cut;
use app_core::search::{self, Row};
use chrono::Local;
use gtk::{gio, glib, pango};
use std::rc::Rc;
use switchyard_proto::{MessageKind, TextSpan};

pub fn button(name: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_widget_name(name);
    button.set_valign(gtk::Align::Center);
    button
}

/// Text from outside, wrapped, from the side its own letters start.
pub fn text(value: &str, css: &[&str]) -> gtk::Label {
    let value = &cut(value, 1_200);
    let label = label(value);
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_hexpand(true);
    direct(&label, is_rtl(value));
    for class in css {
        label.add_css_class(class);
    }
    label
}

fn direct(widget: &impl IsA<gtk::Widget>, rtl: bool) {
    widget.set_direction(if rtl {
        gtk::TextDirection::Rtl
    } else {
        gtk::TextDirection::Ltr
    });
}

/// Outside text with the searched words marked.
pub fn marked(spans: &[TextSpan], css: &[&str]) -> gtk::Label {
    let plain: String = spans.iter().map(|s| s.text.as_str()).collect();
    let label = text("", css);
    label.set_markup(search::markup(spans).trim_end_matches('\n'));
    direct(&label, is_rtl(&plain));
    label
}

pub struct ConversationList {
    pub store: gio::ListStore,
    pub list: gtk::ListView,
    pub scroller: gtk::ScrolledWindow,
    factory: gtk::SignalListItemFactory,
}

impl ConversationList {
    pub fn new() -> ConversationList {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        let list = gtk::ListView::new(
            Some(gtk::NoSelection::new(Some(store.clone()))),
            Some(factory.clone()),
        );
        list.add_css_class("sy-conversation");
        let column = adw::ClampScrollable::new();
        column.set_maximum_size(860);
        column.set_tightening_threshold(760);
        column.set_child(Some(&list));
        ConversationList {
            store,
            list,
            scroller: scrolled(&column),
            factory,
        }
    }

    /// How a row of the store, a `T`, is drawn into the box that it gets.
    pub fn draw_rows<T: 'static>(&self, draw: impl Fn(&gtk::Box, &T) + 'static) {
        self.factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            item.set_activatable(false);
            item.set_focusable(false);
            item.set_child(Some(&gtk::Box::new(gtk::Orientation::Vertical, 0)));
        });
        self.factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            let holder = item.child().and_downcast::<gtk::Box>().expect("its box");
            let row = item.item().and_downcast::<glib::BoxedAnyObject>();
            if let Some(row) = row {
                clear_box(&holder);
                draw(&holder, &row.borrow::<T>());
            }
        });
        self.factory.connect_unbind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            if let Some(holder) = item.child().and_downcast::<gtk::Box>() {
                clear_box(&holder);
            }
        });
    }
}

/// What a row needs besides itself to be drawn.
pub struct Drawn<'a> {
    /// The start of the widget names: "sy-search" or "sy-engine".
    pub prefix: &'a str,
    /// The name of the engine whose messages these are.
    pub agent: &'a str,
    pub current: bool,
    pub fold: Fold,
    /// What is said under a message that is not there in full.
    pub cut_note: &'a str,
}

/// Draws one row. `more` is told "Earlier" (true) or "Later", `toggle` the number of a message
/// that was folded or opened.
pub fn draw_message(
    holder: &gtk::Box,
    row: &Row,
    drawn: Drawn,
    more: impl Fn(bool) + 'static,
    toggle: Rc<dyn Fn(u32)>,
) {
    let (n, kind, at, spans, first, last, is_cut) = match row {
        Row::Earlier | Row::Later => {
            let earlier = matches!(row, Row::Earlier);
            let (end, words) = if earlier {
                ("earlier", "Earlier")
            } else {
                ("later", "Later")
            };
            let button = button(&format!("{}-{end}", drawn.prefix), words);
            button.set_halign(gtk::Align::Start);
            button.add_css_class("sy-message");
            button.connect_clicked(move |_| more(earlier));
            holder.append(&button);
            return;
        }
        Row::Part {
            n,
            kind,
            at,
            spans,
            first,
            last,
            cut,
        } => (*n, *kind, *at, spans, *first, *last, *cut),
    };
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.set_widget_name(&format!("{}-message-{n}", drawn.prefix));
    card.add_css_class("sy-message");
    for (on, class) in [
        (kind == MessageKind::Owner, "sy-owner"),
        (drawn.current, "sy-current"),
        (first, "sy-first"),
        (last, "sy-last"),
    ] {
        if on {
            card.add_css_class(class);
        }
    }
    let fold_button = |shown: &str| {
        let button = gtk::Button::new();
        button.set_widget_name(&format!("{}-fold-{n}", drawn.prefix));
        button.add_css_class("flat");
        button.set_tooltip_text(Some(shown));
        button.update_property(&[gtk::accessible::Property::Label(shown)]);
        let toggle = toggle.clone();
        button.connect_clicked(move |_| toggle(n));
        button
    };
    if first {
        let who = match kind {
            MessageKind::Owner => "You",
            MessageKind::Agent => drawn.agent,
            MessageKind::Command => "Command",
            MessageKind::Output => "Output",
        };
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let who = label(who);
        who.add_css_class("caption-heading");
        line.append(&who);
        if let Some(at) = at {
            let at = dim_label(
                &at.with_timezone(&Local)
                    .format("%-d %b %Y, %H:%M")
                    .to_string(),
            );
            at.add_css_class("caption");
            line.append(&at);
        }
        if drawn.fold == Fold::Open {
            let close = fold_button("Fold");
            close.set_icon_name("pan-down-symbolic");
            line.append(&close);
        }
        card.append(&line);
    }
    let body = marked(spans, &[]);
    if matches!(kind, MessageKind::Command | MessageKind::Output) {
        body.add_css_class("sy-mono");
        direct(&body, false);
    }
    if drawn.fold == Fold::Closed {
        body.set_wrap(false);
        body.set_ellipsize(pango::EllipsizeMode::End);
        // Text of a button is bold; this is the text of the message.
        let plain = pango::AttrList::new();
        plain.insert(pango::AttrInt::new_weight(pango::Weight::Normal));
        body.set_attributes(Some(&plain));
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        content.append(&gtk::Image::from_icon_name("pan-end-symbolic"));
        content.append(&body);
        let open = fold_button("Show all of it");
        open.set_child(Some(&content));
        card.append(&open);
    } else {
        body.set_selectable(true);
        card.append(&body);
    }
    if last && is_cut {
        card.append(&text(drawn.cut_note, &["dim-label", "caption"]));
    }
    holder.append(&card);
}
