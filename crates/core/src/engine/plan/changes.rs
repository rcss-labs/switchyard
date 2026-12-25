//! What changed in the plan: the log that "Since you looked" is read from, and word to the apps.

use super::*;
use std::collections::VecDeque;

/// Changes that are kept, and for how long.
const KEPT: usize = 2000;
const DAYS: i64 = 30;
/// Changes that one answer holds.
const SHOWN: usize = 200;
/// The apps are told at most this often.
const PACE: Duration = Duration::from_secs(2);

/// What the apps were last told of, and when.
#[derive(Default)]
pub(super) struct Told {
    last: Option<Shown>,
    at: Option<Instant>,
    due: bool,
}

type Shown = (
    Vec<PlanGroup>,
    Vec<PlanWait>,
    Vec<String>,
    Option<DateTime<Utc>>,
);

/// `plan-log.jsonl`, the oldest first.
pub(super) fn read(data_dir: &std::path::Path) -> VecDeque<PlanChange> {
    let text = std::fs::read_to_string(data_dir.join(FILE)).unwrap_or_default();
    // A line that was cut off is left out.
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

pub(super) const FILE: &str = "plan-log.jsonl";

pub(super) fn written(log: &VecDeque<PlanChange>) -> std::io::Result<Vec<u8>> {
    let mut text = Vec::new();
    for change in log {
        serde_json::to_writer(&mut text, change)?;
        text.push(b'\n');
    }
    Ok(text)
}

/// Whether a step that was not there before is news: of a goal that was, what is over or needs a
/// look; of a new one, only what needs a look.
pub(super) fn news(state: PlanState, goal_known: bool) -> bool {
    matches!(state, PlanState::Waiting | PlanState::Failed)
        || (goal_known && state == PlanState::Done)
}

pub(super) fn keep(log: &mut VecDeque<PlanChange>, change: PlanChange) {
    let oldest = change.at - chrono::TimeDelta::days(DAYS);
    log.push_back(change);
    while log.len() > KEPT || log.front().is_some_and(|c| c.at < oldest) {
        log.pop_front();
    }
}

/// The changes since the owner looked, newest first: each step once, from how it was then to how
/// it is now. One that went and came back is not among them.
pub(super) fn since(
    log: &VecDeque<PlanChange>,
    seen_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    there: impl Fn(&PlanChange) -> bool,
) -> Vec<PlanChange> {
    let oldest = now - chrono::TimeDelta::days(DAYS);
    let news = log
        .iter()
        .rev()
        .filter(|c| c.at >= oldest && seen_at.is_none_or(|seen| c.at > seen))
        // A line that only says when a step entered as running.
        .filter(|c| (c.from, c.to) != (None, PlanState::Running));
    let mut steps: Vec<PlanChange> = Vec::new();
    let mut at: HashMap<(&str, &str), usize> = HashMap::new();
    for change in news {
        match at.get(&(change.goal.as_str(), change.step.as_str())) {
            // An earlier turn of one that is listed says where it came from.
            Some(&listed) => steps[listed].from = change.from,
            None => {
                at.insert((&change.goal, &change.step), steps.len());
                steps.push(change.clone());
            }
        }
    }
    steps.retain(|c| c.from != Some(c.to) && there(c));
    steps.truncate(SHOWN);
    steps
}

pub(in crate::engine) async fn plan_loop(engine: Arc<Engine>) {
    let mut ticker = tokio::time::interval(engine.cfg.monitor_interval);
    loop {
        ticker.tick().await;
        engine.plan_keep_again();
        if !engine.plan.touched.swap(false, Ordering::SeqCst) {
            continue;
        }
        let engine = engine.clone();
        let looked = tokio::task::spawn_blocking(move || engine.plan_refresh().map(drop));
        if let Ok(Err(e)) = looked.await {
            tracing::warn!("the plan could not be put together: {}", e.message);
        }
    }
}

impl Engine {
    /// Tells the apps when what they show is not what it was.
    pub(super) fn plan_tell(&self, plan: &Plan) {
        let shown = (
            plan.groups.clone(),
            plan.waits.clone(),
            plan.notes.clone(),
            plan.seen_at,
        );
        {
            let mut told = self.plan.told.lock().unwrap();
            if told.last.as_ref() == Some(&shown) {
                return;
            }
            // The first look after a start is not a change.
            if told.last.replace(shown).is_none() {
                return;
            }
        }
        self.plan_changed();
    }

    /// Sends `plan_changed`, now or when the last one is long enough ago.
    pub(in crate::engine) fn plan_changed(&self) {
        let wait = {
            let mut told = self.plan.told.lock().unwrap();
            if told.due {
                return;
            }
            let wait = told
                .at
                .and_then(|at| (at + PACE).checked_duration_since(Instant::now()));
            match wait {
                None => told.at = Some(Instant::now()),
                Some(_) => told.due = true,
            }
            wait
        };
        let Some(wait) = wait else {
            self.bus.publish(&Event::PlanChanged {});
            return;
        };
        let engine = self.arc();
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            {
                let mut told = engine.plan.told.lock().unwrap();
                told.due = false;
                told.at = Some(Instant::now());
            }
            engine.bus.publish(&Event::PlanChanged {});
        });
    }

    /// The owner has looked.
    pub(in crate::engine) fn plan_seen(&self) -> ApiResult {
        let now = self.now();
        self.plan.kept.lock().unwrap().seen_at = Some(now);
        self.plan.broken.lock().unwrap().take();
        self.plan_keep();
        self.plan_answer()
    }
}
