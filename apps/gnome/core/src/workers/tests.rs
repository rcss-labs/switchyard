//! The layout tests of the Mac app (`WorkersLayoutTests.swift`), with the fold rule of the design:
//! above 18 workers, six at a time.

use super::*;
use crate::error::RpcError;
use chrono::Duration;
use WorkerState::{Done, Failed, Running, Stopped, Waiting};

fn worker(id: &str, parent: &str, state: WorkerState) -> Worker {
    Worker {
        id: id.into(),
        parent: (!parent.is_empty()).then(|| parent.into()),
        kind: if id == "main" {
            WorkerKind::Main
        } else {
            WorkerKind::Subagent
        },
        title: format!("Job {id}"),
        role: None,
        model: None,
        state,
        started_at: None,
        ended_at: None,
        activity: None,
    }
}

fn main_agent() -> Worker {
    worker("main", "", Running)
}

fn sub(id: impl AsRef<str>, parent: &str, state: WorkerState) -> Worker {
    worker(id.as_ref(), parent, state)
}

/// Trees of many shapes: every worker hangs under one of those before it.
fn tree(count: usize, spread: u64) -> Vec<Worker> {
    let mut seed = (count as u64) * 31 + spread;
    let mut random = move |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut out = vec![main_agent()];
    for i in 1..count {
        let back = 1 + random(spread) as usize;
        let mut parent = out[out.len().saturating_sub(back)].id.clone();
        if random(3) == 0 {
            parent = "main".into();
        }
        let state = if random(2) == 0 { Running } else { Done };
        out.push(sub(format!("w{i}"), &parent, state));
    }
    out
}

fn at(layout: &Layout, id: &str) -> Point {
    layout
        .boxes
        .iter()
        .find(|b| b.id == id)
        .unwrap_or_else(|| panic!("no box {id}"))
        .at
}

fn shown(layout: &Layout) -> HashSet<&str> {
    layout.boxes.iter().map(|b| b.id.as_str()).collect()
}

fn finished(layout: &Layout) -> HashMap<String, usize> {
    layout
        .boxes
        .iter()
        .filter_map(|b| match &b.content {
            Content::Finished { count, parent } => Some((parent.clone(), *count)),
            Content::Worker(_) => None,
        })
        .collect()
}

fn counts(pairs: &[(&str, usize)]) -> HashMap<String, usize> {
    pairs.iter().map(|(p, c)| (p.to_string(), *c)).collect()
}

fn point(x: f64, y: f64) -> Point {
    Point { x, y }
}

#[test]
fn boxes_never_overlap() {
    for count in [1, 2, 4, 5, 6, 13, 19, 41, 60] {
        for spread in [1, 3, 9] {
            let layout = Layout::new(&tree(count, spread));
            if count <= 19 {
                assert_eq!(
                    layout.boxes.len(),
                    count,
                    "{count} workers, spread {spread}"
                );
            }
            assert_eq!(layout.lines.len() + 1, layout.boxes.len());
            for (i, a) in layout.boxes.iter().enumerate() {
                assert!(
                    a.at.x >= 0.0
                        && a.at.y >= 0.0
                        && a.at.x + BOX_WIDTH <= layout.width
                        && a.at.y + BOX_HEIGHT <= layout.height,
                    "{} is inside the picture",
                    a.id
                );
                for b in &layout.boxes[i + 1..] {
                    assert!(
                        (a.at.x - b.at.x).abs() >= BOX_WIDTH
                            || (a.at.y - b.at.y).abs() >= BOX_HEIGHT,
                        "{} and {}, {count}/{spread}",
                        a.id,
                        b.id
                    );
                }
            }
            // Lines run in right angles from the parent to the child and cross no box.
            for line in &layout.lines {
                let (from, to) = (at(&layout, &line.from), at(&layout, &line.to));
                assert_eq!(
                    line.points.first(),
                    Some(&point(from.x + BOX_WIDTH / 2.0, from.y + BOX_HEIGHT))
                );
                assert_eq!(
                    line.points.last(),
                    Some(&point(to.x + BOX_WIDTH / 2.0, to.y))
                );
                for pair in line.points.windows(2) {
                    let (p, q) = (pair[0], pair[1]);
                    assert!(p.x == q.x || p.y == q.y, "right angles only: {}", line.to);
                    for b in &layout.boxes {
                        if b.id == line.from || b.id == line.to {
                            continue;
                        }
                        let crosses = p.x.min(q.x) - 0.25 < b.at.x + BOX_WIDTH
                            && p.x.max(q.x) + 0.25 > b.at.x
                            && p.y.min(q.y) - 0.25 < b.at.y + BOX_HEIGHT
                            && p.y.max(q.y) + 0.25 > b.at.y;
                        assert!(!crosses, "the line to {} crosses {}", line.to, b.id);
                    }
                }
            }
        }
    }
}

#[test]
fn five_workers_fit_a_panel_of_720() {
    let mut workers = vec![main_agent()];
    workers.extend((1..5).map(|i| sub(format!("w{i}"), "main", Running)));
    let layout = Layout::new(&workers);
    assert_eq!(layout.boxes.len(), 5);
    assert!(layout.width <= 719.0);
    assert_eq!(Viewport::fit(&layout, 719.0, 700.0).scale, 1.0);
}

#[test]
fn a_new_sibling_does_not_reorder_the_others() {
    let mut workers = vec![main_agent()];
    let mut before: HashMap<String, (f64, f64)> = HashMap::new();
    for i in 1..=11 {
        workers.push(sub(format!("w{i}"), "main", Running));
        if i == 2 {
            workers.push(sub("deep", "w1", Running));
        }
        let layout = Layout::new(&workers);
        let names: Vec<String> = (1..=i).map(|n| format!("w{n}")).collect();
        let mut reading = names.clone();
        reading.sort_by(|a, b| {
            let (a, b) = (at(&layout, a), at(&layout, b));
            (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap()
        });
        assert_eq!(reading, names, "read row by row, after {i}");
        // Once the siblings fill a row, nobody who is already there moves: the diagram is held by
        // the main box.
        let origin = at(&layout, "main");
        let held: HashMap<String, (f64, f64)> = layout
            .boxes
            .iter()
            .map(|b| (b.id.clone(), (b.at.x - origin.x, b.at.y - origin.y)))
            .collect();
        if i > 3 {
            for (name, place) in &before {
                assert_eq!(held.get(name), Some(place), "{name} stays when w{i} comes");
            }
        }
        before = held;
    }
}

#[test]
fn finished_ones_fold_above_eighteen_six_at_a_time() {
    let done = |n: usize| {
        let mut w = vec![main_agent()];
        w.extend((1..=n).map(|i| sub(format!("w{i}"), "main", Done)));
        Layout::new(&w)
    };
    assert_eq!(done(18).boxes.len(), 19);
    assert!(finished(&done(18)).is_empty());
    // One more, and the six oldest fold into one box, which comes first.
    let folded = done(19);
    assert_eq!(finished(&folded), counts(&[("main", 6)]));
    assert_eq!(folded.boxes[1].id, "finished:main");
    assert!((1..=6).all(|i| !shown(&folded).contains(format!("w{i}").as_str())));
    assert!((7..=19).all(|i| shown(&folded).contains(format!("w{i}").as_str())));
    // The next five change nothing but the newest; then six more go.
    assert_eq!(finished(&done(24)), counts(&[("main", 6)]));
    assert_eq!(finished(&done(25)), counts(&[("main", 12)]));
    assert_eq!(finished(&done(61)), counts(&[("main", 48)]));

    let mut more = vec![main_agent()];
    more.extend((1..=10).map(|i| sub(format!("r{i}"), "main", Running)));
    more.extend((1..=30).map(|i| sub(format!("a{i}"), "main", [Done, Failed, Stopped][i % 3])));
    more.extend((1..=25).map(|i| sub(format!("b{i}"), "r1", Done)));
    assert_eq!(
        finished(&Layout::new(&more)),
        counts(&[("main", 30), ("r1", 18)]),
        "each parent has its own box"
    );
}

#[test]
fn a_running_descendant_is_never_folded() {
    let mut workers = vec![
        main_agent(),
        sub("old", "main", Done),
        sub("middle", "old", Done),
        sub("busy", "middle", Running),
        sub("asking", "main", Done),
        sub("waits", "asking", Waiting),
    ];
    workers.extend((1..=80).map(|i| sub(format!("w{i}"), "main", Done)));
    let layout = Layout::new(&workers);
    for id in ["old", "middle", "busy", "asking", "waits"] {
        assert!(shown(&layout).contains(id), "{id}");
    }
    assert_eq!(finished(&layout).get("main"), Some(&72));
}

/// What Core should not send must not lose a box.
#[test]
fn an_unknown_parent_and_a_loop_hang_under_main() {
    let layout = Layout::new(&[
        main_agent(),
        sub("lost", "nobody", Running),
        sub("a", "b", Running),
        sub("b", "a", Running),
        sub("lost", "a", Running),
    ]);
    assert_eq!(layout.boxes.len(), 4, "a repeated id counts once");
    let from = |to: &str| {
        layout
            .lines
            .iter()
            .find(|l| l.to == to)
            .unwrap()
            .from
            .clone()
    };
    assert_eq!(from("lost"), "main");
    assert!(layout.lines.iter().filter(|l| l.from == "main").count() >= 2);
}

/// Parents come from logs: they may form loops, name themselves or come later in the list.
#[test]
fn a_loop_of_parents_still_shows_every_box() {
    let pairs = [
        ("a", "b"),
        ("b", "a"),
        ("self", "self"),
        ("x", "y"),
        ("y", "z"),
        ("z", "x"),
        ("early", "late"),
        ("late", "main"),
        ("tail", "x"),
    ];
    let workers: Vec<Worker> = std::iter::once(main_agent())
        .chain(pairs.map(|(id, p)| sub(id, p, Running)))
        .collect();
    let layout = Layout::new(&workers);
    assert_eq!(
        shown(&layout),
        workers.iter().map(|w| w.id.as_str()).collect()
    );
    assert_eq!(layout.lines.len(), workers.len() - 1);
    let early = layout.lines.iter().find(|l| l.to == "early").unwrap();
    assert_eq!(early.from, "late");

    // The same among finished ones, where folding walks up and down them.
    let mut many = vec![
        main_agent(),
        sub("p", "q", Done),
        sub("q", "p", Done),
        sub("busy", "q", Running),
    ];
    many.extend((1..=100).map(|i| sub(format!("w{i}"), &format!("w{}", i % 100 + 1), Done)));
    let folded = Layout::new(&many);
    assert!(shown(&folded).contains("busy"));
    let boxes = folded
        .boxes
        .iter()
        .filter(|b| matches!(b.content, Content::Worker(_)))
        .count();
    assert_eq!(
        finished(&folded).values().sum::<usize>() + boxes,
        many.len(),
        "every worker is a box or counted in one"
    );
}

/// What real sessions hold: a thousand workers, most of them finished commands directly under main.
#[test]
fn a_thousand_workers_leave_a_readable_picture() {
    let mut workers = vec![main_agent()];
    for i in 1..=999usize {
        let running = [200, 600, 990, 995].contains(&i);
        let parent = match i {
            995 => "w994".to_string(),
            994 => "w10".to_string(),
            _ if i % 97 == 0 => format!("w{}", i - 1),
            _ => "main".to_string(),
        };
        let mut w = sub(
            format!("w{i}"),
            &parent,
            if running { Running } else { Done },
        );
        w.kind = WorkerKind::Command;
        workers.push(w);
    }
    let started = std::time::Instant::now();
    let layout = Layout::new(&workers);
    let taken = started.elapsed();
    println!(
        "layout of 1000 workers: {taken:?}, {} boxes",
        layout.boxes.len()
    );
    assert!(taken.as_millis() < 250, "{taken:?}");
    assert!(!layout.boxes.is_empty() && layout.boxes.len() <= 30);
    for id in ["w10", "w200", "w600", "w990", "w994", "w995"] {
        assert!(shown(&layout).contains(id), "{id}");
    }
    assert!(Viewport::fit(&layout, 719.0, 690.0).scale >= 0.75);

    // And a chain a thousand deep, which real logs should never hold, neither hangs nor crashes.
    let mut chain = vec![main_agent()];
    chain.extend((1..1000).map(|i| {
        let parent = if i == 1 {
            "main".to_string()
        } else {
            format!("c{}", i - 1)
        };
        sub(format!("c{i}"), &parent, Running)
    }));
    assert_eq!(Layout::new(&chain).boxes.len(), 1000);
}

#[test]
fn lines_to_running_boxes_are_marked() {
    let layout = Layout::new(&[
        main_agent(),
        sub("a", "main", Running),
        sub("b", "main", Done),
    ]);
    let running: Vec<&str> = layout
        .lines
        .iter()
        .filter(|l| l.running)
        .map(|l| l.to.as_str())
        .collect();
    assert_eq!(running, ["a"]);
}

#[test]
fn fit_shows_everything_and_new_work_does_not_move_the_main_box() {
    let layout = Layout::new(&tree(19, 3));
    let (width, height) = (400.0, 300.0);
    let fit = Viewport::fit(&layout, width, height);
    assert!(fit.scale > 0.0 && fit.scale < 1.0);
    let offset = fit.offset(&layout);
    assert!(offset.x >= -0.5 && offset.y >= -0.5);
    assert!(offset.x + layout.width * fit.scale <= width + 0.5);
    assert!(offset.y + layout.height * fit.scale <= height + 0.5);

    // Moved or zoomed by the owner: the main box stays where it is on screen.
    let on_screen = |workers: &[Worker], v: Viewport| {
        let l = Layout::new(workers);
        let (main, offset) = (at(&l, "main"), v.offset(&l));
        point(main.x * v.scale + offset.x, main.y * v.scale + offset.y)
    };
    let kept = fit.zoomed(2.0, point(300.0, 200.0), fit.scale);
    assert_eq!(kept.scale, fit.scale * 2.0);
    let a = [main_agent(), sub("a", "main", Running)];
    let b = [
        main_agent(),
        sub("a", "main", Running),
        sub("b", "main", Running),
    ];
    assert_eq!(on_screen(&a, kept), on_screen(&b, kept));
    assert_eq!(kept.zoomed(100.0, point(0.0, 0.0), fit.scale).scale, 2.0);
    assert_eq!(kept.zoomed(0.001, point(0.0, 0.0), 0.2).scale, 0.2);
    assert_eq!(kept.zoomed(0.001, point(0.0, 0.0), 0.8).scale, 0.3);
    let moved = kept.moved(10.0, -4.0);
    assert_eq!(
        (moved.anchor.x, moved.anchor.y),
        (kept.anchor.x + 10.0, kept.anchor.y - 4.0)
    );
}

#[test]
fn a_large_picture_opens_at_a_size_that_can_be_read() {
    let small = Layout::new(&[main_agent(), sub("a", "main", Running)]);
    assert_eq!(
        Viewport::opening(&small, 700.0, 600.0),
        Viewport::fit(&small, 700.0, 600.0)
    );
    let mut workers = vec![main_agent()];
    workers.extend((1..=60).map(|i| sub(format!("w{i}"), "main", Running)));
    let layout = Layout::new(&workers);
    assert!(Viewport::fit(&layout, 700.0, 600.0).scale < 0.7);
    let open = Viewport::opening(&layout, 700.0, 600.0);
    assert_eq!(open.scale, 0.7);
    assert_eq!(
        open.anchor,
        point((700.0 - BOX_WIDTH * 0.7) / 2.0, MARGIN * 0.7)
    );
}

#[test]
fn a_box_says_its_job_state_time_and_parent() {
    let now = DateTime::from_timestamp(100_000, 0).unwrap();
    let mut w = sub("a", "main", Running);
    w.title = "Side panel".into();
    w.model = Some("claude-sonnet-5-6".into());
    w.started_at = Some(now - Duration::seconds(40));
    assert_eq!(duration(&w, now).as_deref(), Some("40s"));
    assert_eq!(
        duration(&w, now + Duration::seconds(320)).as_deref(),
        Some("6m")
    );
    assert_eq!(
        duration(&w, now + Duration::seconds(4280)).as_deref(),
        Some("1h 12m")
    );
    assert_eq!(subtitle(&w, now), "Sonnet 5.6 · 40s");
    assert_eq!(status(&w), "Running");
    w.activity = Some("Editing a file".into());
    assert_eq!(status(&w), "Editing a file");
    assert_eq!(
        accessibility_label(&w, Some("Main agent")),
        "Side panel, running, started by Main agent"
    );

    w.state = Failed;
    w.ended_at = Some(now + Duration::seconds(20));
    assert_eq!(
        duration(&w, now + Duration::seconds(9999)).as_deref(),
        Some("1m")
    );
    assert_eq!(status(&w), "Failed", "a finished worker says how it ended");

    // A command has no model; a stopped one without an end has no time.
    let mut c = sub("c", "main", Stopped);
    c.kind = WorkerKind::Command;
    c.started_at = Some(now);
    assert_eq!(subtitle(&c, now), "Background");
    assert_eq!(status(&c), "Stopped");
    let mut m = worker("main", "", Waiting);
    m.title = "Main agent".into();
    assert_eq!(accessibility_label(&m, None), "Main agent, waiting for you");
    assert_eq!(state_word(Done), "Done");
}

fn answer(workers: Vec<Worker>) -> RpcResult<WorkersAnswer> {
    Ok(WorkersAnswer {
        supported: true,
        workers,
    })
}

#[test]
fn an_unchanged_answer_changes_nothing() {
    let mut model = Model::default();
    assert!(model.watch("s1"));
    assert!(!model.watch("s1"));
    assert!(model.answer(answer(vec![main_agent()])).redraw);
    assert_eq!(model.phase, Phase::Loaded);
    assert_eq!(model.answer(answer(vec![main_agent()])), Changed::default());
    // One failed question keeps the picture.
    let lost = || Err(RpcError::Local("no answer".into()));
    assert_eq!(model.answer(lost()), Changed::default());
    assert_eq!(model.workers.len(), 1);

    model.select(Some("main"));
    let detail = WorkerDetail {
        task: Some("x".into()),
        steps: vec![],
    };
    assert!(
        !model.detail("s2", "main", detail.clone()),
        "of another agent"
    );
    assert!(
        !model.detail("s1", "other", detail.clone()),
        "of another box"
    );
    assert!(model.detail("s1", "main", detail.clone()));
    assert!(!model.detail("s1", "main", detail.clone()));
    assert_eq!(model.chosen().unwrap().id, "main");
    model.select(None);
    assert_eq!(model.detail, None);

    assert!(model.watch("s2"));
    assert_eq!(
        (model.phase.clone(), model.workers.len()),
        (Phase::Loading, 0)
    );
    assert!(model.answer(lost()).redraw);
    assert!(matches!(model.phase, Phase::Failed(_)));
}

#[test]
fn an_old_core_and_unknown_logs_are_told_apart() {
    let mut model = Model::default();
    model.watch("s1");
    let old = Err(RpcError::Rpc {
        code: -32601,
        message: "method not found".into(),
    });
    let stops = Changed {
        redraw: true,
        stop: true,
    };
    assert_eq!(model.answer(old), stops);
    assert_eq!(model.phase, Phase::CoreTooOld);
    model.watch("s2");
    let unknown = Ok(WorkersAnswer {
        supported: false,
        workers: vec![],
    });
    let again = Changed {
        redraw: true,
        stop: false,
    };
    assert_eq!(model.answer(unknown), again);
    assert_eq!(model.phase, Phase::Unsupported);
}

#[test]
fn a_worker_of_a_later_version_is_left_out_of_the_answer() {
    let answer: WorkersAnswer = serde_json::from_str(
        r#"{"supported":true,"workers":[
            {"id":"main","parent":null,"kind":"main","title":"Main agent","role":null,"model":null,
             "state":"waiting","started_at":null,"ended_at":null,"activity":null},
            {"id":"y","parent":"main","kind":"dream","title":"?","role":null,"model":null,
             "state":"running","started_at":null,"ended_at":null,"activity":null}]}"#,
    )
    .unwrap();
    assert!(answer.supported);
    assert_eq!(answer.workers.len(), 1);
}
