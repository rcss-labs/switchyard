//! The strip of icons beside an agent's terminal and the panel it opens over the terminal. The panel
//! is an overlay, so the terminal never changes its size. The terminal area is not inside the panel:
//! Escape there stays the agent's.

use adw::prelude::*;
use app_core::panel::Panel;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SLIDE_MILLISECONDS: u32 = 200;

type Changed = Box<dyn Fn(Option<Panel>)>;
type Inset = Rc<dyn Fn(i32)>;
/// True when the open panel used Escape for something of its own.
type Escape = Rc<dyn Fn(Panel) -> bool>;

pub struct PanelHost {
    /// The terminal area with the panel over it, and the strip.
    pub root: gtk::Box,
    overlay: gtk::Overlay,
    card: gtk::Box,
    title: gtk::Label,
    /// Lets the Workers panel cover the whole terminal area.
    fill: gtk::Button,
    filled: Cell<bool>,
    pages: gtk::Stack,
    buttons: Vec<(Panel, gtk::ToggleButton)>,
    open: Cell<Option<Panel>>,
    /// The panel on the card, which stays on it while it slides out.
    last: Cell<Panel>,
    /// How much of the card has slid in, from 0 to 1.
    progress: Rc<Cell<f64>>,
    slide: adw::TimedAnimation,
    changed: RefCell<Option<Changed>>,
    /// Told how far a card on the terminal area has to move aside.
    inset: RefCell<Option<Inset>>,
    escape: RefCell<Option<Escape>>,
}

impl PanelHost {
    /// `area` is what the panels lie over; `pages` is the content of each panel.
    pub fn new(area: &impl IsA<gtk::Widget>, pages: &[(Panel, gtk::Widget)]) -> Rc<PanelHost> {
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(area));
        overlay.set_hexpand(true);
        overlay.set_vexpand(true);
        overlay.set_overflow(gtk::Overflow::Hidden);

        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.set_widget_name("sy-panel");
        card.add_css_class("sy-side-panel");
        card.set_focusable(true);
        card.set_visible(false);
        card.set_overflow(gtk::Overflow::Hidden);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.add_css_class("sy-side-panel-head");
        let title = gtk::Label::new(None);
        title.add_css_class("heading");
        title.set_xalign(0.0);
        title.set_hexpand(true);
        head.append(&title);
        let fill = gtk::Button::new();
        fill.set_widget_name("sy-panel-fill");
        fill.add_css_class("flat");
        fill.set_focus_on_click(false);
        fill.set_visible(false);
        head.append(&fill);
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.set_widget_name("sy-panel-close");
        close.add_css_class("flat");
        close.set_focus_on_click(false);
        close.set_tooltip_text(Some("Close"));
        close.update_property(&[gtk::accessible::Property::Label("Close panel")]);
        head.append(&close);
        card.append(&head);
        card.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        // A page that is not shown does not set the width of the one that is.
        stack.set_hhomogeneous(false);
        for (panel, page) in pages {
            stack.add_named(page, Some(panel.name()));
        }
        card.append(&stack);
        overlay.add_overlay(&card);

        let strip = gtk::Box::new(gtk::Orientation::Vertical, 6);
        strip.set_widget_name("sy-panel-strip");
        strip.add_css_class("sy-side-strip");
        let buttons: Vec<(Panel, gtk::ToggleButton)> = Panel::ALL
            .into_iter()
            .map(|panel| {
                let button = gtk::ToggleButton::new();
                button.set_icon_name(panel.icon());
                button.set_widget_name(&format!("sy-panel-{}", panel.name()));
                button.add_css_class("flat");
                // The keyboard stays with the agent.
                button.set_focus_on_click(false);
                button.set_tooltip_text(Some(panel.title()));
                button.update_property(&[gtk::accessible::Property::Label(panel.title())]);
                strip.append(&button);
                (panel, button)
            })
            .collect();

        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.set_vexpand(true);
        root.append(&overlay);
        root.append(&strip);

        let progress = Rc::new(Cell::new(0.0));
        let (value, moved) = (progress.clone(), overlay.downgrade());
        let target = adw::CallbackAnimationTarget::new(move |v| {
            value.set(v);
            if let Some(overlay) = moved.upgrade() {
                overlay.queue_allocate();
            }
        });
        // Skipped by libadwaita when the desktop asks for no animation.
        let slide = adw::TimedAnimation::new(&overlay, 0.0, 1.0, SLIDE_MILLISECONDS, target);
        slide.set_easing(adw::Easing::EaseOutCubic);

        let this = Rc::new(PanelHost {
            root,
            overlay,
            card,
            title,
            fill,
            filled: Cell::new(false),
            pages: stack,
            buttons,
            open: Cell::new(None),
            last: Cell::new(Panel::Brief),
            progress,
            slide,
            changed: RefCell::new(None),
            inset: RefCell::new(None),
            escape: RefCell::new(None),
        });
        this.connect(area.upcast_ref(), &close);
        this
    }

    fn connect(self: &Rc<Self>, area: &gtk::Widget, close: &gtk::Button) {
        for (panel, button) in &self.buttons {
            let (weak, panel) = (Rc::downgrade(self), *panel);
            button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.set_open((this.open() != Some(panel)).then_some(panel));
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.fill.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.toggle_fill();
            }
        });
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.set_open(None);
            }
        });
        let weak = Rc::downgrade(self);
        self.slide.connect_done(move |_| {
            if let Some(this) = weak.upgrade() {
                if this.open().is_none() {
                    this.card.set_visible(false);
                }
            }
        });

        // At the right of the terminal area, as wide as the panel but never wider than the area.
        let weak = Rc::downgrade(self);
        self.overlay
            .connect_get_child_position(move |overlay, child| {
                let this = weak.upgrade()?;
                let width = this.width(overlay.width());
                // GTK wants a widget measured before it is given a size.
                let (min, ..) = child.measure(gtk::Orientation::Horizontal, -1);
                let width = width.max(min);
                let slid = (f64::from(width) * this.progress.get()).round() as i32;
                // The window may have been resized: the card below moves with it, after this layout.
                let weak = Rc::downgrade(&this);
                glib::idle_add_local_once(move || {
                    if let Some(this) = weak.upgrade() {
                        this.tell_inset();
                    }
                });
                Some(gdk::Rectangle::new(
                    overlay.width() - slid,
                    0,
                    width,
                    overlay.height(),
                ))
            });

        // A click on the terminal area closes the panel, once the button is up: what was clicked
        // there gets the click first. Claims by the terminal or a button do not hide it from this.
        let clicks = gtk::EventControllerLegacy::new();
        clicks.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (weak, pressed) = (Rc::downgrade(self), Cell::new(false));
        clicks.connect_event(move |_, event| {
            let primary = event
                .downcast_ref::<gdk::ButtonEvent>()
                .is_some_and(|b| b.button() == gdk::BUTTON_PRIMARY);
            match event.event_type() {
                gdk::EventType::ButtonPress if primary => pressed.set(true),
                gdk::EventType::TouchBegin => pressed.set(true),
                gdk::EventType::ButtonRelease | gdk::EventType::TouchEnd
                    if pressed.replace(false) =>
                {
                    let weak = weak.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(this) = weak.upgrade() {
                            this.set_open(None);
                        }
                    });
                }
                _ => {}
            }
            glib::Propagation::Proceed
        });
        area.add_controller(clicks);

        // A click anywhere in the panel puts the keyboard there, also where nothing takes it.
        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, _, _, _| {
            if let Some(this) = weak.upgrade() {
                if !this.has_keyboard() {
                    this.card.grab_focus();
                }
            }
        });
        self.card.add_controller(click);

        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let held = gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK
                | gdk::ModifierType::META_MASK;
            match weak.upgrade() {
                Some(this) if key == gdk::Key::Escape && !modifiers.intersects(held) => {
                    let used = this.escape.borrow().clone();
                    let open = this.open();
                    if !used.zip(open).is_some_and(|(used, panel)| used(panel)) {
                        this.set_open(None);
                    }
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.card.add_controller(keys);
    }

    pub fn open(&self) -> Option<Panel> {
        self.open.get()
    }

    /// Told after a panel was opened, switched or closed.
    pub fn set_on_changed(&self, f: impl Fn(Option<Panel>) + 'static) {
        *self.changed.borrow_mut() = Some(Box::new(f));
    }

    pub fn set_on_inset(&self, f: impl Fn(i32) + 'static) {
        *self.inset.borrow_mut() = Some(Rc::new(f));
    }

    pub fn set_on_escape(&self, f: impl Fn(Panel) -> bool + 'static) {
        *self.escape.borrow_mut() = Some(Rc::new(f));
    }

    fn width(&self, area: i32) -> i32 {
        if self.filled.get() {
            area
        } else {
            self.last.get().width(area)
        }
    }

    pub fn toggle_fill(&self) {
        if self.open() == Some(Panel::Workers) {
            self.filled.set(!self.filled.get());
            self.overlay.queue_allocate();
            self.tell_inset();
        }
    }

    /// The button that fills the terminal area: only for the workers, and only where there is something
    /// left to fill.
    fn show_fill(&self) {
        let area = self.overlay.width();
        let offered = self.open() == Some(Panel::Workers) && area > Panel::Workers.width(area);
        if self.fill.is_visible() != offered {
            self.fill.set_visible(offered);
        }
        let (icon, title) = if self.filled.get() {
            ("view-restore-symbolic", "Back to the side")
        } else {
            ("view-fullscreen-symbolic", "Fill the terminal area")
        };
        if self.fill.icon_name().as_deref() != Some(icon) {
            self.fill.set_icon_name(icon);
            self.fill.set_tooltip_text(Some(title));
            self.fill
                .update_property(&[gtk::accessible::Property::Label(title)]);
        }
    }

    fn has_keyboard(&self) -> bool {
        let focus = self.card.root().and_then(|root| root.focus());
        focus.is_some_and(|f| {
            &f == self.card.upcast_ref::<gtk::Widget>() || f.is_ancestor(&self.card)
        })
    }

    fn tell_inset(&self) {
        self.show_fill();
        // Filled, nothing is left beside the panel for a card to move to.
        let inset = self
            .open()
            .filter(|_| !self.filled.get())
            .map_or(0, |panel| panel.card_inset(self.overlay.width()));
        let tell = self.inset.borrow().clone();
        if let Some(tell) = tell {
            tell(inset);
        }
    }

    fn button(&self, panel: Panel) -> Option<&gtk::ToggleButton> {
        self.buttons.iter().find(|b| b.0 == panel).map(|b| &b.1)
    }

    /// Whether the strip has the icon of this panel.
    pub fn set_offered(&self, panel: Panel, offered: bool) {
        if let Some(button) = self.button(panel) {
            button.set_visible(offered);
        }
    }

    /// A dot on the icon: what is in the panel waits for the owner.
    pub fn set_marked(&self, panel: Panel, marked: bool) {
        let Some(button) = self.button(panel) else {
            return;
        };
        let title = if marked {
            button.add_css_class("sy-needs-you");
            format!("{}: needs you", panel.title())
        } else {
            button.remove_css_class("sy-needs-you");
            panel.title().to_string()
        };
        if button.tooltip_text().as_deref() != Some(&title) {
            button.set_tooltip_text(Some(&title));
            button.update_property(&[gtk::accessible::Property::Label(&title)]);
        }
    }

    pub fn set_open(&self, panel: Option<Panel>) {
        let before = self.open.replace(panel);
        for (of, button) in &self.buttons {
            button.set_active(panel == Some(*of));
        }
        if before == panel {
            return;
        }
        if let Some(panel) = panel {
            let had_keyboard = self.has_keyboard();
            self.last.set(panel);
            self.filled.set(false);
            self.title.set_label(panel.title());
            self.card
                .update_property(&[gtk::accessible::Property::Label(panel.title())]);
            self.pages.set_visible_child_name(panel.name());
            self.card.set_visible(true);
            // The page that had the keyboard may be the one that just went.
            if had_keyboard {
                self.card.grab_focus();
            }
        }
        // Switching leaves the card where it is; opening and closing slide it.
        if before.is_none() || panel.is_none() {
            let from = self.progress.get();
            self.slide.reset();
            self.slide.set_value_from(from);
            self.slide
                .set_value_to(if panel.is_some() { 1.0 } else { 0.0 });
            self.slide.play();
        }
        self.overlay.queue_allocate();
        self.tell_inset();
        if let Some(changed) = self.changed.borrow().as_ref() {
            changed(panel);
        }
    }
}
