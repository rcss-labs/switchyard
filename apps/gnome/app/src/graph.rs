//! Small drawn widgets for the Usage and Machine screens: a line graph with hover values, a one-row
//! sparkline for tables, a round gauge and a stacked bar chart. They draw with cairo, take their ink from the
//! widget's own text colour and from `AdwStyleManager`, so light and dark both work, and carry an
//! accessible description with the values in words. Labels are ordinary GtkLabels laid around the drawing,
//! so fonts, scaling and right-to-left follow the desktop.

use adw::prelude::*;
use app_core::agent_kinds::Kind;
use app_core::machine::{self, Resource, Series};
use app_core::usage::{self, DayBar, Metric};
use chrono::{DateTime, Local, NaiveDate, Utc};
use gtk::cairo;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Rgb = (f64, f64, f64);

fn is_dark() -> bool {
    adw::StyleManager::default().is_dark()
}

/// Signal Orange, a little deeper on light backgrounds so a thin line keeps its contrast.
pub fn orange() -> Rgb {
    if is_dark() {
        (0.961, 0.455, 0.0)
    } else {
        (0.850, 0.380, 0.0)
    }
}

/// The blue of Codex and of the chosen agent.
pub fn blue() -> Rgb {
    if is_dark() {
        (0.384, 0.627, 0.918)
    } else {
        (0.110, 0.443, 0.847)
    }
}

pub fn tool_colour(tool: Kind) -> Rgb {
    match tool {
        Kind::CLAUDE => orange(),
        Kind::CODEX => blue(),
        Kind::OPENCODE => green(),
        _ => (0.5, 0.5, 0.5),
    }
}

/// The green of OpenCode.
fn green() -> Rgb {
    if is_dark() {
        (0.341, 0.890, 0.537)
    } else {
        (0.149, 0.635, 0.412)
    }
}

fn ink(area: &gtk::DrawingArea) -> Rgb {
    let c = area.color();
    (c.red() as f64, c.green() as f64, c.blue() as f64)
}

fn paint(cr: &cairo::Context, (r, g, b): Rgb, alpha: f64) {
    cr.set_source_rgba(r, g, b, alpha);
}

fn local_time(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%H:%M").to_string()
}

pub fn local_clock(at: DateTime<Utc>) -> String {
    local_time(at)
}

fn small_label(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("caption");
    l.add_css_class("dim-label");
    l.add_css_class("numeric");
    l
}

fn drawing_area(height: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .accessible_role(gtk::AccessibleRole::Img)
        .content_height(height)
        .hexpand(true)
        .build();
    area.set_content_width(40);
    area
}

fn describe(area: &gtk::DrawingArea, text: &str) {
    area.update_property(&[gtk::accessible::Property::Label(text)]);
}

/// Strokes the known stretches of a series. A missing value breaks the line instead of being drawn as zero.
#[allow(clippy::too_many_arguments)]
fn stroke_series(
    cr: &cairo::Context,
    values: &[Option<f64>],
    (left, top, width, height): (f64, f64, f64, f64),
    scale_top: f64,
    (colour, alpha): (Rgb, f64),
    line_width: f64,
) {
    if values.len() < 2 || scale_top <= 0.0 {
        return;
    }
    let step = width / (values.len() - 1) as f64;
    paint(cr, colour, alpha);
    cr.set_line_width(line_width);
    cr.set_line_join(cairo::LineJoin::Round);
    let mut open = false;
    for (i, value) in values.iter().enumerate() {
        match value {
            Some(v) => {
                let x = left + step * i as f64;
                let y = top + height * (1.0 - (v / scale_top).clamp(0.0, 1.0));
                if open {
                    cr.line_to(x, y);
                } else {
                    cr.move_to(x, y);
                    open = true;
                }
            }
            None => {
                if open {
                    let _ = cr.stroke();
                    open = false;
                }
            }
        }
    }
    if open {
        let _ = cr.stroke();
    }
}

// ----- line graph -----

const AXIS_WIDTH: i32 = 66;
const PLOT_TOP: f64 = 8.0;
const PLOT_BOTTOM: f64 = 8.0;

struct LineState {
    series: Option<Series>,
    top: f64,
    hover: Option<usize>,
    show_selected: bool,
}

/// One resource over time: grey for the whole computer, orange for all agents, blue for the chosen agent.
/// Told which point the pointer is over, or None when it leaves.
type HoverHandler = Rc<RefCell<Option<Box<dyn Fn(Option<usize>)>>>>;

pub struct LineGraph {
    pub root: gtk::Box,
    pub area: gtk::DrawingArea,
    y_labels: [gtk::Label; 3],
    x_labels: [gtk::Label; 3],
    state: Rc<RefCell<LineState>>,
    on_hover: HoverHandler,
}

impl LineGraph {
    pub fn new(height: i32) -> Rc<LineGraph> {
        let area = drawing_area(height);
        let state = Rc::new(RefCell::new(LineState {
            series: None,
            top: 100.0,
            hover: None,
            show_selected: true,
        }));
        let y_labels = [small_label(""), small_label(""), small_label("")];
        for (label, valign) in
            y_labels
                .iter()
                .zip([gtk::Align::Start, gtk::Align::Center, gtk::Align::End])
        {
            label.set_halign(gtk::Align::End);
            label.set_valign(valign);
            label.set_margin_end(2);
        }
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&area));
        for label in &y_labels {
            overlay.add_overlay(label);
        }
        let x_labels = [small_label(""), small_label(""), small_label("")];
        x_labels[0].set_halign(gtk::Align::Start);
        x_labels[1].set_halign(gtk::Align::Center);
        x_labels[2].set_halign(gtk::Align::End);
        let times = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        times.set_margin_end(AXIS_WIDTH);
        for label in &x_labels {
            label.set_hexpand(true);
            times.append(label);
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 2);
        root.append(&overlay);
        root.append(&times);

        let graph = Rc::new(LineGraph {
            root,
            area: area.clone(),
            y_labels,
            x_labels,
            state: state.clone(),
            on_hover: Rc::new(RefCell::new(None)),
        });

        let draw_state = state.clone();
        area.set_draw_func(move |area, cr, width, height| {
            draw_lines(area, cr, width as f64, height as f64, &draw_state.borrow());
        });

        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&graph);
        motion.connect_motion(move |_, x, _| {
            if let Some(g) = weak.upgrade() {
                let width = g.area.width() as f64 - AXIS_WIDTH as f64 - 4.0;
                let index = if width > 0.0 {
                    let count = g.state.borrow().series.as_ref().map_or(0, Series::len);
                    machine::point_at(count, (x - 4.0) / width)
                } else {
                    None
                };
                g.set_hover(index);
            }
        });
        let weak = Rc::downgrade(&graph);
        motion.connect_leave(move |_| {
            if let Some(g) = weak.upgrade() {
                g.set_hover(None);
            }
        });
        area.add_controller(motion);
        graph
    }

    pub fn connect_hover(&self, f: impl Fn(Option<usize>) + 'static) {
        *self.on_hover.borrow_mut() = Some(Box::new(f));
    }

    fn set_hover(&self, index: Option<usize>) {
        if self.state.borrow().hover == index {
            return;
        }
        self.state.borrow_mut().hover = index;
        self.area.queue_draw();
        if let Some(f) = self.on_hover.borrow().as_ref() {
            f(index);
        }
    }

    /// Moves the crosshair without telling the listener, for graphs that follow another one.
    pub fn hover_to(&self, index: Option<usize>) {
        if self.state.borrow().hover != index {
            self.state.borrow_mut().hover = index;
            self.area.queue_draw();
        }
    }

    /// Shows `series`. `description` is read out by a screen reader.
    pub fn set(&self, resource: Resource, series: Series, show_selected: bool, description: &str) {
        let (top, ticks) = machine::scale(resource, &series);
        for (label, value) in self.y_labels.iter().zip([ticks[2], ticks[1], ticks[0]]) {
            label.set_text(&machine::format_axis(resource, value));
        }
        if let (Some(first), Some(last)) = (series.times.first(), series.times.last()) {
            let middle = series.times[series.len() / 2];
            self.x_labels[0].set_text(&local_time(*first));
            self.x_labels[1].set_text(&local_time(middle));
            self.x_labels[2].set_text(&local_time(*last));
        } else {
            for l in &self.x_labels {
                l.set_text("");
            }
        }
        {
            let mut state = self.state.borrow_mut();
            let keep = state.hover.filter(|i| *i < series.len());
            state.series = Some(series);
            state.top = top;
            state.show_selected = show_selected;
            state.hover = keep;
        }
        describe(&self.area, description);
        self.area.queue_draw();
    }
}

fn draw_lines(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    width: f64,
    height: f64,
    state: &LineState,
) {
    let fg = ink(area);
    let plot = (
        4.0,
        PLOT_TOP,
        (width - AXIS_WIDTH as f64 - 4.0).max(1.0),
        (height - PLOT_TOP - PLOT_BOTTOM).max(1.0),
    );
    // A quiet grid: bottom, middle and top.
    paint(cr, fg, 0.10);
    cr.set_line_width(1.0);
    for k in 0..3 {
        let y = (plot.1 + plot.3 * k as f64 / 2.0).round() + 0.5;
        cr.move_to(plot.0, y);
        cr.line_to(plot.0 + plot.2, y);
        let _ = cr.stroke();
    }
    let Some(series) = &state.series else { return };
    // The whole computer is a softer grey than the coloured lines.
    stroke_series(cr, &series.total, plot, state.top, (fg, 0.55), 1.4);
    stroke_series(cr, &series.agents, plot, state.top, (orange(), 1.0), 1.4);
    if state.show_selected {
        stroke_series(cr, &series.selected, plot, state.top, (blue(), 1.0), 1.4);
    }
    if let Some(i) = state
        .hover
        .filter(|i| *i < series.len() && series.len() > 1)
    {
        let x = plot.0 + plot.2 * i as f64 / (series.len() - 1) as f64;
        paint(cr, fg, 0.35);
        cr.set_line_width(1.0);
        cr.move_to(x.round() + 0.5, plot.1);
        cr.line_to(x.round() + 0.5, plot.1 + plot.3);
        let _ = cr.stroke();
        let y_of = |v: f64| plot.1 + plot.3 * (1.0 - (v / state.top).clamp(0.0, 1.0));
        for (value, colour) in [
            (series.total[i], fg),
            (series.agents[i], orange()),
            (series.selected[i], blue()),
        ] {
            if let Some(v) = value {
                paint(cr, colour, 1.0);
                cr.arc(x, y_of(v), 3.0, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            }
        }
    }
}

// ----- sparkline -----

/// An empty drawing for one table row; `set_sparkline` gives it its values.
pub fn sparkline_area() -> gtk::DrawingArea {
    let area = drawing_area(20);
    area.set_valign(gtk::Align::Center);
    area
}

/// One thin line for a table row. `values` are percentages of the whole computer. The scale is at least 10,
/// so an idle agent is a flat line at the bottom, not noise stretched to the top.
pub fn set_sparkline(area: &gtk::DrawingArea, values: Vec<Option<f64>>, description: &str) {
    let highest = values
        .iter()
        .flatten()
        .copied()
        .fold(0.0, f64::max)
        .max(10.0);
    set_sparkline_to(area, values, highest, description);
}

/// The same line on a scale given by the caller, so the rows of one list can share it.
pub fn set_sparkline_to(
    area: &gtk::DrawingArea,
    values: Vec<Option<f64>>,
    highest: f64,
    description: &str,
) {
    area.set_draw_func(move |_, cr, width, height| {
        let plot = (1.0, 2.0, width as f64 - 2.0, height as f64 - 4.0);
        stroke_series(cr, &values, plot, highest, (orange(), 1.0), 1.3);
    });
    describe(area, description);
    area.queue_draw();
}

// ----- round gauge -----

pub struct RoundGauge {
    pub root: gtk::Overlay,
    area: gtk::DrawingArea,
    fraction: Rc<Cell<Option<f64>>>,
    text: gtk::Label,
}

impl RoundGauge {
    pub fn new() -> RoundGauge {
        let area = gtk::DrawingArea::builder()
            .accessible_role(gtk::AccessibleRole::Img)
            .content_width(76)
            .content_height(76)
            .build();
        let fraction: Rc<Cell<Option<f64>>> = Rc::default();
        let draw_fraction = fraction.clone();
        area.set_draw_func(move |area, cr, width, height| {
            let (w, h) = (width as f64, height as f64);
            let radius = w.min(h) / 2.0 - 4.0;
            cr.set_line_width(5.0);
            cr.set_line_cap(cairo::LineCap::Round);
            paint(cr, ink(area), 0.14);
            cr.arc(w / 2.0, h / 2.0, radius, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            if let Some(f) = draw_fraction.get().filter(|f| *f > 0.0) {
                paint(cr, orange(), 1.0);
                let start = -std::f64::consts::FRAC_PI_2;
                cr.arc(
                    w / 2.0,
                    h / 2.0,
                    radius,
                    start,
                    start + std::f64::consts::TAU * f.max(0.02),
                );
                let _ = cr.stroke();
            }
        });
        let text = gtk::Label::new(None);
        text.add_css_class("numeric");
        text.add_css_class("heading");
        let root = gtk::Overlay::new();
        root.set_child(Some(&area));
        text.set_halign(gtk::Align::Center);
        text.set_valign(gtk::Align::Center);
        root.add_overlay(&text);
        root.set_halign(gtk::Align::Center);
        RoundGauge {
            root,
            area,
            fraction,
            text,
        }
    }

    pub fn set(&self, fraction: Option<f64>, percent_text: &str, description: &str) {
        self.fraction.set(fraction);
        self.text.set_text(percent_text);
        describe(&self.area, description);
        self.area.queue_draw();
    }
}

// ----- stacked bar chart -----

/// What a part of a bar is painted with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fill {
    Tool(Kind),
    /// Agents deleted before Core kept their tool, in neutral grey.
    Deleted,
    /// A model: its own colour, or the neutral one for a model without.
    Model(Option<u32>),
}

/// The style classes of the colours of models, for swatches and bars drawn by the stylesheet.
pub const MODEL_CSS_CLASSES: [&str; 7] = [
    "sy-m-rose",
    "sy-m-olive",
    "sy-m-opus",
    "sy-m-codex",
    "sy-m-sonnet",
    "sy-m-haiku",
    "sy-neutral",
];

/// The style class of a model's colour; the neutral one for a model without.
pub fn model_css(colour: Option<u32>) -> &'static str {
    match colour {
        Some(0xD96500) => "sy-m-opus",
        Some(0x2F7FE0) => "sy-m-codex",
        Some(0x1F9D8B) => "sy-m-sonnet",
        Some(0xA869D6) => "sy-m-haiku",
        Some(0xC2477F) => "sy-m-rose",
        Some(0x6B7A1F) => "sy-m-olive",
        _ => "sy-neutral",
    }
}

/// The colour of a model as a drawing colour.
pub fn hex_rgb(hex: u32) -> Rgb {
    (
        ((hex >> 16) & 0xFF) as f64 / 255.0,
        ((hex >> 8) & 0xFF) as f64 / 255.0,
        (hex & 0xFF) as f64 / 255.0,
    )
}

struct BarState {
    /// One bar per day: its parts from the bottom up.
    bars: Vec<Vec<(Fill, f64)>>,
    top: f64,
    hover: Option<usize>,
    /// Width of the column of figures at the left; none when the chart has no axis.
    axis: f64,
}

/// Cost or tokens per day, the tools or the models stacked.
pub struct BarChart {
    pub root: gtk::Box,
    pub area: gtk::DrawingArea,
    y_labels: [gtk::Label; 3],
    x_labels: [gtk::Label; 3],
    dates: gtk::Box,
    state: Rc<RefCell<BarState>>,
    on_hover: HoverHandler,
}

const BAR_AXIS: i32 = 52;

impl BarChart {
    pub fn new(height: i32) -> Rc<BarChart> {
        Self::build(height, true)
    }

    /// A small chart for one model: no figures at the side, only the dates below.
    pub fn without_axis(height: i32) -> Rc<BarChart> {
        Self::build(height, false)
    }

    fn build(height: i32, with_axis: bool) -> Rc<BarChart> {
        let area = drawing_area(height);
        let axis = if with_axis { BAR_AXIS as f64 } else { 0.0 };
        let state = Rc::new(RefCell::new(BarState {
            bars: vec![],
            top: 1.0,
            hover: None,
            axis,
        }));
        let y_labels = [small_label(""), small_label(""), small_label("")];
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&area));
        // The grid lines are top, middle and bottom, and so are the labels.
        let aligns = [gtk::Align::Start, gtk::Align::Center, gtk::Align::End];
        for (label, valign) in y_labels.iter().zip(aligns) {
            label.set_halign(gtk::Align::Start);
            label.set_valign(valign);
            label.set_visible(with_axis);
            overlay.add_overlay(label);
        }
        let x_labels = [small_label(""), small_label(""), small_label("")];
        x_labels[0].set_halign(gtk::Align::Start);
        x_labels[1].set_halign(gtk::Align::Center);
        x_labels[2].set_halign(gtk::Align::End);
        let dates = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dates.set_margin_start(axis as i32);
        for l in &x_labels {
            l.set_hexpand(true);
            dates.append(l);
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 2);
        root.append(&overlay);
        root.append(&dates);

        let chart = Rc::new(BarChart {
            root,
            area: area.clone(),
            y_labels,
            x_labels,
            dates,
            state: state.clone(),
            on_hover: Rc::new(RefCell::new(None)),
        });
        let draw_state = state.clone();
        area.set_draw_func(move |area, cr, width, height| {
            draw_bars(area, cr, width as f64, height as f64, &draw_state.borrow());
        });
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&chart);
        motion.connect_motion(move |_, x, _| {
            if let Some(c) = weak.upgrade() {
                let axis = c.state.borrow().axis;
                let width = c.area.width() as f64 - axis;
                let count = c.state.borrow().bars.len();
                let index = if width > 0.0 {
                    usage::slot_at(count, (x - axis) / width)
                } else {
                    None
                };
                c.set_hover(index);
            }
        });
        let weak = Rc::downgrade(&chart);
        motion.connect_leave(move |_| {
            if let Some(c) = weak.upgrade() {
                c.set_hover(None);
            }
        });
        area.add_controller(motion);
        chart
    }

    pub fn connect_hover(&self, f: impl Fn(Option<usize>) + 'static) {
        *self.on_hover.borrow_mut() = Some(Box::new(f));
    }

    fn set_hover(&self, index: Option<usize>) {
        if self.state.borrow().hover == index {
            return;
        }
        self.state.borrow_mut().hover = index;
        self.area.queue_draw();
        if let Some(f) = self.on_hover.borrow().as_ref() {
            f(index);
        }
    }

    /// The tools stacked, one bar for each day.
    pub fn set(&self, days: Vec<DayBar>, metric: Metric, description: &str) {
        let (top, ticks) = usage::chart_scale(&days, metric);
        let bars = days
            .iter()
            .map(|day| {
                let mut parts = vec![];
                // Every tool that has totals, so that a day adds up to what it says.
                let others = day.others.iter().map(|(tool, _)| *tool);
                for tool in [Kind::CLAUDE, Kind::CODEX].into_iter().chain(others) {
                    parts.push((Fill::Tool(tool), day.value(tool, metric)));
                }
                // Deleted agents, stacked last in neutral grey.
                parts.push((Fill::Deleted, day.deleted.value(metric)));
                parts
            })
            .collect();
        let labels: Vec<NaiveDate> = days.iter().map(|d| d.day).collect();
        self.show(bars, &labels, top, ticks, metric, description);
    }

    /// The models stacked, one bar for each day; `series` is one model's colour and its value on each day,
    /// the first at the bottom.
    pub fn set_models(
        &self,
        days: &[NaiveDate],
        series: &[(Fill, Vec<f64>)],
        metric: Metric,
        description: &str,
    ) {
        let bars: Vec<Vec<(Fill, f64)>> = (0..days.len())
            .map(|i| {
                series
                    .iter()
                    .map(|(fill, values)| (*fill, values.get(i).copied().unwrap_or(0.0)))
                    .collect()
            })
            .collect();
        let highest = bars
            .iter()
            .map(|bar| bar.iter().map(|(_, v)| v).sum::<f64>())
            .fold(0.0, f64::max);
        let top = usage::nice_ceiling(highest);
        self.show(bars, days, top, [0.0, top / 2.0, top], metric, description);
    }

    fn show(
        &self,
        bars: Vec<Vec<(Fill, f64)>>,
        days: &[NaiveDate],
        top: f64,
        ticks: [f64; 3],
        metric: Metric,
        description: &str,
    ) {
        // Labels from the top down.
        for (label, value) in self.y_labels.iter().zip([ticks[2], ticks[1], ticks[0]]) {
            label.set_text(&usage::format_axis(metric, value));
        }
        let fmt = |d: &NaiveDate| d.format("%-d %b").to_string();
        if let (Some(first), Some(last)) = (days.first(), days.last()) {
            self.x_labels[0].set_text(&fmt(first));
            self.x_labels[1].set_text(&fmt(&days[days.len() / 2]));
            self.x_labels[2].set_text(&fmt(last));
        }
        {
            let mut state = self.state.borrow_mut();
            state.hover = state.hover.filter(|i| *i < bars.len());
            state.bars = bars;
            state.top = top;
        }
        describe(&self.area, description);
        self.area.queue_draw();
    }

    /// The date labels under a chart without figures, at its edge.
    pub fn set_dates_margin(&self, margin: i32) {
        self.dates.set_margin_start(margin);
    }
}

fn fill_colour(fill: Fill, ink: Rgb) -> (Rgb, f64) {
    match fill {
        Fill::Tool(tool) => (tool_colour(tool), 1.0),
        Fill::Deleted => (ink, 0.45),
        Fill::Model(Some(hex)) => (hex_rgb(hex), 1.0),
        Fill::Model(None) => (ink, 0.45),
    }
}

fn draw_bars(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    width: f64,
    height: f64,
    state: &BarState,
) {
    let fg = ink(area);
    let plot_left = state.axis;
    let plot_width = (width - plot_left).max(1.0);
    let plot_top = 7.0;
    let plot_height = (height - plot_top - 1.0).max(1.0);
    paint(cr, fg, 0.10);
    cr.set_line_width(1.0);
    for k in 0..3 {
        let y = (plot_top + plot_height * k as f64 / 2.0).round() + 0.5;
        cr.move_to(plot_left, y);
        cr.line_to(width, y);
        let _ = cr.stroke();
    }
    let count = state.bars.len();
    if count == 0 {
        return;
    }
    let slot = plot_width / count as f64;
    let bar = (slot * 0.72).max(1.0);
    for (i, parts) in state.bars.iter().enumerate() {
        let x = plot_left + slot * i as f64 + (slot - bar) / 2.0;
        let dim = state.hover.is_some_and(|h| h != i);
        let alpha = if dim { 0.4 } else { 1.0 };
        let mut floor = plot_top + plot_height;
        for (fill, value) in parts {
            if *value <= 0.0 {
                continue;
            }
            let h = (plot_height * value / state.top).max(1.0);
            let (colour, strength) = fill_colour(*fill, fg);
            paint(cr, colour, alpha * strength);
            cr.rectangle(x, floor - h, bar, h);
            let _ = cr.fill();
            floor -= h;
        }
    }
}

// ----- one value broken into parts -----

/// A single bar cut into parts, the width of each its share: what the tokens of a model were.
pub fn share_bar() -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .accessible_role(gtk::AccessibleRole::Img)
        .content_height(12)
        .hexpand(true)
        .build();
    area.set_content_width(40);
    area
}

/// Draws `parts` (a share between 0 and 1 and a strength of the model's colour) side by side.
pub fn set_share_bar(
    area: &gtk::DrawingArea,
    colour: Option<u32>,
    parts: Vec<(f64, f64)>,
    description: &str,
) {
    area.set_draw_func(move |area, cr, width, height| {
        let (base, _) = fill_colour(Fill::Model(colour), ink(area));
        let gap = 2.0;
        let room = (width as f64 - gap * parts.len().saturating_sub(1) as f64).max(1.0);
        let mut x = 0.0;
        for (share, strength) in &parts {
            let w = (room * share).max(3.0);
            paint(cr, base, *strength);
            cr.rectangle(x, 0.0, w.min(width as f64 - x), height as f64);
            let _ = cr.fill();
            x += w + gap;
        }
    });
    describe(area, description);
    area.queue_draw();
}

/// A small line of one model's cost or tokens over the days, for a table row.
pub fn set_trend(
    area: &gtk::DrawingArea,
    values: Vec<f64>,
    top: f64,
    colour: Option<u32>,
    description: &str,
) {
    area.set_draw_func(move |area, cr, width, height| {
        let (base, strength) = fill_colour(Fill::Model(colour), ink(area));
        let values: Vec<Option<f64>> = values.iter().map(|v| Some(*v)).collect();
        let plot = (1.0, 2.0, width as f64 - 2.0, height as f64 - 4.0);
        // The grey of a model without a colour stays grey; a colour is drawn full.
        let strength = if colour.is_some() {
            strength.max(0.8)
        } else {
            0.6
        };
        stroke_series(cr, &values, plot, top, (base, strength), 1.4);
    });
    describe(area, description);
    area.queue_draw();
}
