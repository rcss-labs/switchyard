//! The diagram of who works inside one agent (`sessions.workers`): where every box and line goes, how
//! the picture lies in the panel, the words on a box, and what is known about the agent on screen.
//! The same rules as the Mac app
//! (docs/superpowers/specs/2026-12-23-workers-diagram-design.md). Sizes are pixels at zoom 1.

use crate::error::RpcResult;
use crate::usage::model_label;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use switchyard_proto::{Worker, WorkerDetail, WorkerKind, WorkerState};

pub const BOX_WIDTH: f64 = 208.0;
pub const BOX_HEIGHT: f64 = 66.0;
const GAP: f64 = 16.0;
const ROW_GAP: f64 = 32.0;
const RAIL: f64 = 16.0;
const COLUMNS: f64 = 3.0;
pub const MARGIN: f64 = 20.0;
/// With more workers than this under the main agent, finished ones fold away,
const FOLD_ABOVE: usize = 18;
/// this many at a time, so that the picture moves once for six finished ones.
const FOLD_STEP: usize = 6;

/// `sessions.workers`. A worker of a kind or state this version does not know is left out, not the
/// whole picture.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "RawAnswer")]
pub struct WorkersAnswer {
    pub supported: bool,
    pub workers: Vec<Worker>,
}

#[derive(Deserialize)]
struct RawAnswer {
    supported: bool,
    #[serde(default)]
    workers: Vec<serde_json::Value>,
}

impl From<RawAnswer> for WorkersAnswer {
    fn from(raw: RawAnswer) -> Self {
        WorkersAnswer {
            supported: raw.supported,
            workers: raw
                .workers
                .into_iter()
                .filter_map(|w| serde_json::from_value(w).ok())
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// Index into the workers the layout was made from.
    Worker(usize),
    /// Finished workers of one parent, folded away.
    Finished { count: usize, parent: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: String,
    pub content: Content,
    /// The top left corner; every box is `BOX_WIDTH` by `BOX_HEIGHT`.
    pub at: Point,
}

/// From a parent's lower edge to a child's upper edge, in right angles.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub from: String,
    pub to: String,
    pub points: Vec<Point>,
    /// The box it leads to is running.
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    /// The main agent's box is first.
    pub boxes: Vec<Node>,
    pub lines: Vec<Line>,
    pub width: f64,
    pub height: f64,
}

impl Layout {
    /// `workers` in Core's order: by start, the main agent first. Nothing recurses: nothing limits how
    /// deep the logs say the tree goes.
    pub fn new(workers: &[Worker]) -> Layout {
        // A repeated id counts once.
        let mut at: HashMap<&str, usize> = HashMap::new();
        let mut all: Vec<usize> = vec![];
        for (i, w) in workers.iter().enumerate() {
            if !at.contains_key(w.id.as_str()) {
                at.insert(w.id.as_str(), all.len());
                all.push(i);
            }
        }
        if all.is_empty() {
            return Layout::default();
        }
        let main = at.get("main").copied().unwrap_or(0);
        let parents = parents(workers, &all, &at, main);
        let mut children = vec![vec![]; all.len()];
        for (w, parent) in parents.iter().enumerate() {
            if w != main {
                children[*parent].push(w);
            }
        }
        let hidden = folded(workers, &all, main, &parents, &children);

        let mut folds = vec![0; all.len()];
        for w in (0..all.len()).filter(|w| hidden[*w]) {
            // Counted at the nearest parent that is still shown.
            let mut p = parents[w];
            while hidden[p] {
                p = parents[p];
            }
            folds[p] += 1;
        }

        // The shown tree, level by level: every block comes after its parent.
        let worker_of = |w: usize| &workers[all[w]];
        let mut blocks = vec![Block::new(Some(main), worker_of(main))];
        let mut next = 0;
        while next < blocks.len() {
            if let Some(w) = blocks[next].worker {
                // The fold box stands for the oldest ones, so it comes first.
                if folds[w] > 0 {
                    let child = blocks.len();
                    blocks[next].children.push(child);
                    blocks.push(Block::fold(&worker_of(w).id, folds[w]));
                }
                for &c in children[w].iter().filter(|c| !hidden[**c]) {
                    let child = blocks.len();
                    blocks[next].children.push(child);
                    blocks.push(Block::new(Some(c), worker_of(c)));
                }
            }
            next += 1;
        }
        for i in (0..blocks.len()).rev() {
            arrange(i, &mut blocks);
        }

        let mut origins = vec![
            Point {
                x: MARGIN,
                y: MARGIN
            };
            blocks.len()
        ];
        let width = blocks[0].width + 2.0 * MARGIN;
        let height = blocks[0].height + 2.0 * MARGIN;
        let mut layout = Layout {
            boxes: vec![],
            lines: vec![],
            width,
            height,
        };
        for i in 0..blocks.len() {
            let origin = origins[i];
            let moved = |p: Point| Point {
                x: origin.x + p.x,
                y: origin.y + p.y,
            };
            let routes = std::mem::take(&mut blocks[i].routes);
            for (&child, points) in blocks[i].children.iter().zip(routes) {
                origins[child] = moved(blocks[child].place);
                layout.lines.push(Line {
                    from: blocks[i].id.clone(),
                    to: blocks[child].id.clone(),
                    points: points.into_iter().map(moved).collect(),
                    running: blocks[child].running,
                });
            }
            let block = &blocks[i];
            layout.boxes.push(Node {
                id: block.id.clone(),
                content: match block.worker {
                    Some(w) => Content::Worker(all[w]),
                    None => Content::Finished {
                        count: block.folded,
                        parent: block.id["finished:".len()..].to_string(),
                    },
                },
                at: moved(Point {
                    x: block.center - BOX_WIDTH / 2.0,
                    y: 0.0,
                }),
            });
        }
        layout
    }

    fn main_at(&self) -> Point {
        self.boxes.first().map(|b| b.at).unwrap_or_default()
    }
}

/// The parent of every worker. An unknown parent, or a loop of parents, is the main agent.
fn parents(
    workers: &[Worker],
    all: &[usize],
    at: &HashMap<&str, usize>,
    main: usize,
) -> Vec<usize> {
    let mut parents: Vec<usize> = all
        .iter()
        .enumerate()
        .map(|(w, &i)| {
            workers[i]
                .parent
                .as_deref()
                .and_then(|p| at.get(p).copied())
                .filter(|p| *p != w && w != main)
                .unwrap_or(main)
        })
        .collect();
    for w in 0..parents.len() {
        let (mut up, mut visited) = (w, HashSet::new());
        while up != main && visited.insert(up) {
            up = parents[up];
        }
        if up != main {
            parents[w] = main;
        }
    }
    parents
}

fn is_live(state: WorkerState) -> bool {
    matches!(state, WorkerState::Running | WorkerState::Waiting)
}

/// With more than `FOLD_ABOVE` workers under the main agent, the oldest finished ones whose whole
/// subtree is finished are hidden, `FOLD_STEP` at a time.
fn folded(
    workers: &[Worker],
    all: &[usize],
    main: usize,
    parents: &[usize],
    children: &[Vec<usize>],
) -> Vec<bool> {
    let mut hidden = vec![false; all.len()];
    let under_main = all.len() - 1;
    if under_main <= FOLD_ABOVE {
        return hidden;
    }
    let mut busy = vec![false; all.len()];
    for w in 0..all.len() {
        if is_live(workers[all[w]].state) {
            let mut up = w;
            while !busy[up] {
                busy[up] = true;
                if up == main {
                    break;
                }
                up = parents[up];
            }
        }
    }
    let mut to_hide = (under_main - FOLD_ABOVE).div_ceil(FOLD_STEP) * FOLD_STEP;
    for w in 0..all.len() {
        if to_hide == 0 {
            break;
        }
        if w == main || busy[w] || hidden[w] {
            continue;
        }
        // Its subtree, parents before children.
        let (mut subtree, mut next) = (vec![w], 0);
        while next < subtree.len() {
            let of = subtree[next];
            subtree.extend_from_slice(&children[of]);
            next += 1;
        }
        // A subtree larger than what is still too many goes from its youngest, deepest end.
        for &one in subtree.iter().rev() {
            if to_hide > 0 && !hidden[one] {
                hidden[one] = true;
                to_hide -= 1;
            }
        }
    }
    hidden
}

/// A box with everything under it.
struct Block {
    id: String,
    /// None for a "+N finished" box.
    worker: Option<usize>,
    folded: usize,
    running: bool,
    children: Vec<usize>,
    width: f64,
    height: f64,
    /// Where its own box's middle is in it.
    center: f64,
    /// Where it starts in its parent's block.
    place: Point,
    /// The line to each child, from the start of this block.
    routes: Vec<Vec<Point>>,
}

impl Block {
    fn new(worker: Option<usize>, of: &Worker) -> Block {
        Block {
            id: of.id.clone(),
            worker,
            folded: 0,
            running: of.state == WorkerState::Running,
            children: vec![],
            width: BOX_WIDTH,
            height: BOX_HEIGHT,
            center: BOX_WIDTH / 2.0,
            place: Point::default(),
            routes: vec![],
        }
    }

    fn fold(parent: &str, count: usize) -> Block {
        Block {
            id: format!("finished:{parent}"),
            worker: None,
            folded: count,
            running: false,
            children: vec![],
            width: BOX_WIDTH,
            height: BOX_HEIGHT,
            center: BOX_WIDTH / 2.0,
            place: Point::default(),
            routes: vec![],
        }
    }
}

/// Children go side by side under their parent, centred, and wrap into further rows when they are
/// wider than `COLUMNS` boxes. The rows after the first are reached by a rail at the left edge, so that
/// no line crosses a box. The children are already arranged.
fn arrange(index: usize, blocks: &mut [Block]) {
    let children = blocks[index].children.clone();
    if children.is_empty() {
        return;
    }
    let limit = COLUMNS * BOX_WIDTH + (COLUMNS - 1.0) * GAP;
    let mut rows: Vec<(Vec<usize>, f64)> = vec![];
    for child in children {
        let width = blocks[child].width;
        match rows.last_mut() {
            Some(row) if row.1 + GAP + width <= limit => {
                row.0.push(child);
                row.1 += GAP + width;
            }
            _ => rows.push((vec![child], width)),
        }
    }
    let wrapped = rows.len() > 1;
    let widest = rows.iter().map(|r| r.1).fold(BOX_WIDTH, f64::max);
    let width = if wrapped { RAIL + widest } else { widest };

    let mut tops = vec![];
    let (mut y, mut height) = (BOX_HEIGHT + ROW_GAP, BOX_HEIGHT);
    for (row, row_width) in &rows {
        let mut x = if wrapped {
            RAIL
        } else {
            (width - row_width) / 2.0
        };
        tops.push(y);
        let mut tallest: f64 = 0.0;
        for &child in row {
            blocks[child].place = Point { x, y };
            x += blocks[child].width + GAP;
            tallest = tallest.max(blocks[child].height);
        }
        height = y + tallest;
        y = height + ROW_GAP;
    }

    // The parent stands over the boxes of its first row.
    let middle = |b: &Block| b.place.x + b.center;
    let first = &rows[0].0;
    let center = (middle(&blocks[first[0]]) + middle(&blocks[first[first.len() - 1]])) / 2.0;
    let center = center.clamp(BOX_WIDTH / 2.0, width - BOX_WIDTH / 2.0);

    let first_bus = BOX_HEIGHT + ROW_GAP / 2.0;
    let mut routes = vec![];
    for (r, (row, _)) in rows.iter().enumerate() {
        for &child in row {
            let x = middle(&blocks[child]);
            let p = |x, y| Point { x, y };
            let mut points = vec![p(center, BOX_HEIGHT), p(center, first_bus)];
            if r > 0 {
                let bus = tops[r] - ROW_GAP / 2.0;
                points.extend([p(RAIL / 2.0, first_bus), p(RAIL / 2.0, bus), p(x, bus)]);
            } else {
                points.push(p(x, first_bus));
            }
            points.push(p(x, blocks[child].place.y));
            routes.push(simplified(points));
        }
    }
    let block = &mut blocks[index];
    block.routes = routes;
    block.width = width;
    block.height = height;
    block.center = center;
}

/// Without points that change nothing: repeated ones and those in the middle of a straight stretch.
fn simplified(points: Vec<Point>) -> Vec<Point> {
    let mut out: Vec<Point> = vec![];
    for p in points {
        if let Some(last) = out.last() {
            if (last.x - p.x).abs() < 0.5 && (last.y - p.y).abs() < 0.5 {
                continue;
            }
        }
        if out.len() > 1 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            if (a.x == b.x && b.x == p.x) || (a.y == b.y && b.y == p.y) {
                let end = out.len() - 1;
                out[end] = p;
                continue;
            }
        }
        out.push(p);
    }
    out
}

/// How the diagram lies in the panel: its scale, and where the main agent's box is, so that new work
/// never moves it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub scale: f64,
    pub anchor: Point,
}

const LARGEST: f64 = 2.0;
/// The smallest zoom by hand; a picture too large for it can still be shown whole.
const SMALLEST: f64 = 0.3;
/// The picture never opens smaller than this.
const READABLE: f64 = 0.7;

impl Viewport {
    /// Everything, centred sideways, at the top, and never larger than it is.
    pub fn fit(layout: &Layout, width: f64, height: f64) -> Viewport {
        if layout.width <= 0.0 || width <= 0.0 || height <= 0.0 {
            return Viewport {
                scale: 1.0,
                anchor: Point::default(),
            };
        }
        let scale = (width / layout.width).min(height / layout.height).min(1.0);
        let left = (width - layout.width * scale) / 2.0;
        let main = layout.main_at();
        Viewport {
            scale,
            anchor: Point {
                x: left + main.x * scale,
                y: main.y * scale,
            },
        }
    }

    /// The fit, but never too small to read: then the main box is at the top, in the middle.
    pub fn opening(layout: &Layout, width: f64, height: f64) -> Viewport {
        let fit = Viewport::fit(layout, width, height);
        if fit.scale >= READABLE {
            return fit;
        }
        Viewport {
            scale: READABLE,
            anchor: Point {
                x: (width - BOX_WIDTH * READABLE) / 2.0,
                y: MARGIN * READABLE,
            },
        }
    }

    /// Zoomed with `point` of the view staying where it is.
    pub fn zoomed(self, factor: f64, point: Point, fit: f64) -> Viewport {
        let next = (self.scale * factor).max(SMALLEST.min(fit)).min(LARGEST);
        let k = next / self.scale;
        Viewport {
            scale: next,
            anchor: Point {
                x: point.x + (self.anchor.x - point.x) * k,
                y: point.y + (self.anchor.y - point.y) * k,
            },
        }
    }

    pub fn moved(self, dx: f64, dy: f64) -> Viewport {
        Viewport {
            scale: self.scale,
            anchor: Point {
                x: self.anchor.x + dx,
                y: self.anchor.y + dy,
            },
        }
    }

    /// Where the picture's top left corner is in the view.
    pub fn offset(self, layout: &Layout) -> Point {
        let main = layout.main_at();
        Point {
            x: self.anchor.x - main.x * self.scale,
            y: self.anchor.y - main.y * self.scale,
        }
    }
}

/// "40s", "6m", "1h 12m": how long it has run, or ran. None when that is not known.
pub fn duration(worker: &Worker, now: DateTime<Utc>) -> Option<String> {
    let start = worker.started_at?;
    let end = worker
        .ended_at
        .or_else(|| is_live(worker.state).then_some(now))?;
    let seconds = (end - start).num_seconds().max(0);
    Some(match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        _ => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
    })
}

/// The model (or "Background" for a command) and the time.
pub fn subtitle(worker: &Worker, now: DateTime<Utc>) -> String {
    let what = match worker.kind {
        WorkerKind::Command => Some("Background".to_string()),
        _ => worker
            .model
            .as_deref()
            .filter(|m| !m.is_empty())
            .map(model_label),
    };
    [what, duration(worker, now)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What it does now, or in words how it stands.
pub fn status(worker: &Worker) -> String {
    match worker.activity.as_deref() {
        Some(activity) if is_live(worker.state) && !activity.is_empty() => activity.to_string(),
        _ => state_word(worker.state).to_string(),
    }
}

pub fn state_word(state: WorkerState) -> &'static str {
    match state {
        WorkerState::Running => "Running",
        WorkerState::Waiting => "Waiting for you",
        WorkerState::Done => "Done",
        WorkerState::Failed => "Failed",
        WorkerState::Stopped => "Stopped",
    }
}

pub fn accessibility_label(worker: &Worker, parent: Option<&str>) -> String {
    let mut label = format!(
        "{}, {}",
        worker.title,
        state_word(worker.state).to_lowercase()
    );
    if let Some(parent) = parent {
        label.push_str(&format!(", started by {parent}"));
    }
    label
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Loading,
    Loaded,
    /// Core could not read the CLI's logs.
    Unsupported,
    /// A Core that does not know `sessions.workers`.
    CoreTooOld,
    Failed(String),
}

/// What one answer changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Changed {
    /// Something else is to be shown.
    pub redraw: bool,
    /// Asking again is of no use.
    pub stop: bool,
}

/// What is known about the agent whose workers are on screen.
#[derive(Debug, Default)]
pub struct Model {
    pub agent: Option<String>,
    pub phase: Phase,
    pub workers: Vec<Worker>,
    /// The box whose details are open.
    pub selected: Option<String>,
    pub detail: Option<WorkerDetail>,
}

impl Model {
    /// Another agent starts with nothing. True when it is another one.
    pub fn watch(&mut self, agent: &str) -> bool {
        if self.agent.as_deref() == Some(agent) {
            return false;
        }
        *self = Model {
            agent: Some(agent.to_string()),
            ..Model::default()
        };
        true
    }

    pub fn answer(&mut self, answer: RpcResult<WorkersAnswer>) -> Changed {
        let (phase, workers, stop) = match answer {
            Ok(a) => {
                let phase = if a.supported {
                    Phase::Loaded
                } else {
                    Phase::Unsupported
                };
                (phase, Some(a.workers), false)
            }
            Err(e) if e.is_method_not_found() => (Phase::CoreTooOld, None, true),
            // The picture there is stays; without one, say why.
            Err(_) if !self.workers.is_empty() => return Changed::default(),
            Err(e) => (Phase::Failed(e.user_message()), None, false),
        };
        let mut redraw = phase != self.phase;
        self.phase = phase;
        if let Some(workers) = workers {
            if workers != self.workers {
                self.workers = workers;
                redraw = true;
            }
        }
        Changed { redraw, stop }
    }

    /// Opens the details of a box, or closes them.
    pub fn select(&mut self, worker: Option<&str>) {
        if self.selected.as_deref() != worker {
            self.selected = worker.map(str::to_string);
            self.detail = None;
        }
    }

    /// The answer of `sessions.worker` for `agent` and `worker`. True when the details changed.
    pub fn detail(&mut self, agent: &str, worker: &str, detail: WorkerDetail) -> bool {
        let wanted =
            self.agent.as_deref() == Some(agent) && self.selected.as_deref() == Some(worker);
        if !wanted || self.detail.as_ref() == Some(&detail) {
            return false;
        }
        self.detail = Some(detail);
        true
    }

    pub fn chosen(&self) -> Option<&Worker> {
        let id = self.selected.as_deref()?;
        self.workers.iter().find(|w| w.id == id)
    }
}

#[cfg(test)]
mod tests;
