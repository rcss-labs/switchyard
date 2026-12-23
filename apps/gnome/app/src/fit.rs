//! The layout of a sideways scroller: as wide as it is given, as high as its content is at that width.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

#[derive(Default)]
pub struct Imp;

#[glib::object_subclass]
impl ObjectSubclass for Imp {
    const NAME: &'static str = "SyFitHeight";
    type Type = FitHeight;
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
        let Some((scroll, content)) = parts(widget) else {
            return (0, 0, -1, -1);
        };
        let (narrowest, natural, ..) = content.measure(gtk::Orientation::Horizontal, -1);
        if orientation == gtk::Orientation::Horizontal {
            // It scrolls, so it never asks the page to be wide.
            return (0, natural, -1, -1);
        }
        let width = if for_size < 0 { natural } else { for_size };
        let (_, mut height, ..) = content.measure(gtk::Orientation::Vertical, width.max(narrowest));
        if narrowest > width {
            height += scroll
                .hscrollbar()
                .measure(gtk::Orientation::Vertical, -1)
                .1;
        }
        (height, height, -1, -1)
    }

    fn allocate(&self, widget: &gtk::Widget, width: i32, height: i32, baseline: i32) {
        if let Some((scroll, _)) = parts(widget) {
            scroll.allocate(width, height, baseline, None);
        }
    }
}

/// The scrolled window and what it scrolls.
fn parts(widget: &gtk::Widget) -> Option<(gtk::ScrolledWindow, gtk::Widget)> {
    let scroll = widget.first_child().and_downcast::<gtk::ScrolledWindow>()?;
    let content = scroll.child().and_downcast::<gtk::Viewport>()?.child()?;
    Some((scroll, content))
}

glib::wrapper! {
    pub struct FitHeight(ObjectSubclass<Imp>) @extends gtk::LayoutManager;
}

pub fn fit_height() -> FitHeight {
    glib::Object::new()
}
