//! Held notifications: the gate in front of the notices and the one summary after it
//! (docs/api.md, "Calendar and held notifications").
//!
//! None is lost. A notice is held only once it is in the file, else it is sent. What a hold kept
//! leaves the file only after its summary reached a subscriber.

use super::*;
use crate::bus::NoticeGate;
use chrono::TimeDelta;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64};
use std::sync::{MutexGuard, PoisonError};
use switchyard_proto::{Event, Hold, HoldReason, NoticeKind, SessionState};

const FILE: &str = "held_notices.json";
/// Notices that are kept; further ones are only counted.
const MOST_KEPT: usize = 200;
/// Titles after "Also:".
const MOST_NAMED: usize = 5;
const LONGEST_SUMMARY: usize = 500;
/// No hold lasts longer without a summary.
const LONGEST_HOLD: TimeDelta = TimeDelta::hours(4);
/// How long the calendar is waited for after a start.
const FIRST_ANSWER: TimeDelta = TimeDelta::seconds(60);
/// A wall clock that went back further than this would make a hold longer than it was meant.
const STEP_BACK: TimeDelta = TimeDelta::seconds(60);
/// Between two `hold_changed` for a change of the count alone.
const COUNT_EVERY: TimeDelta = TimeDelta::seconds(2);

/// The meeting that holds, as the calendar loop sees it.
#[derive(Clone, PartialEq, Eq)]
pub struct MeetingHold {
    pub title: String,
    pub until: DateTime<Utc>,
    /// The start of the chain: one that began before "Show them now" holds no more.
    pub starts: DateTime<Utc>,
}

impl std::fmt::Debug for MeetingHold {
    /// Without the title, which is in no log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeetingHold")
            .field("starts", &self.starts)
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Kept {
    kind: NoticeKind,
    session_id: Option<String>,
    /// Absent in the file when it names a meeting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    at: DateTime<Utc>,
}

/// Notices that one summary speaks of.
#[derive(Debug, Clone, Default)]
struct Pile {
    kept: Vec<Kept>,
    more: BTreeMap<NoticeKind, u32>,
    /// The file of an earlier run could not be read: what it held can only be mentioned.
    unreadable: bool,
    /// The meeting, when it is known. Never written.
    meeting: Option<String>,
}

impl Pile {
    fn is_empty(&self) -> bool {
        self.kept.is_empty() && self.more.is_empty() && !self.unreadable
    }

    fn count(&self) -> u32 {
        self.kept.len() as u32 + self.more.values().sum::<u32>()
    }

    fn add(&mut self, other: Pile) {
        if other.is_empty() {
            return;
        }
        self.kept.extend(other.kept);
        for (kind, n) in other.more {
            *self.more.entry(kind).or_default() += n;
        }
        self.unreadable |= other.unreadable;
        self.meeting = other.meeting;
    }

    /// Takes away what `told` had, which is the front of this one.
    fn take_away(&mut self, told: &Pile) {
        self.kept.drain(..told.kept.len());
        for (kind, n) in &told.more {
            if let Some(left) = self.more.get_mut(kind) {
                *left -= n;
            }
        }
        self.more.retain(|_, n| *n > 0);
        self.unreadable &= !told.unreadable;
    }
}

/// The file. No body of a notice and no title of a meeting is in it.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    manual_until: Option<DateTime<Utc>>,
    /// Since when the hold that is on has lasted.
    began: Option<DateTime<Utc>>,
    /// When the owner last asked to see what was held.
    released_at: Option<DateTime<Utc>>,
    kept: Vec<Kept>,
    more: BTreeMap<NoticeKind, u32>,
    unreadable: bool,
}

#[derive(Default)]
struct State {
    manual_until: Option<DateTime<Utc>>,
    meeting: Option<MeetingHold>,
    /// Some while a hold is on.
    began: Option<DateTime<Utc>>,
    released_at: Option<DateTime<Utc>>,
    /// After a start, while the calendar's first answer is waited for: until when, or `None`
    /// until the loop runs, which counts the time.
    waiting: Option<Option<DateTime<Utc>>>,
    /// What the hold that is on keeps.
    held: Pile,
    /// Of holds that ended, and whose summary has not reached anybody yet.
    due: Pile,
    last_now: Option<DateTime<Utc>>,
    /// What the apps were last told, and when.
    told: Hold,
    told_at: Option<DateTime<Utc>>,
    /// What the file holds, as far as is known.
    written: Vec<u8>,
    /// The last write failed, and that has been said.
    failing: bool,
}

impl State {
    fn meeting_runs(&self, now: DateTime<Utc>) -> bool {
        self.meeting.as_ref().is_some_and(|m| {
            m.until > now && self.released_at.is_none_or(|released| m.starts > released)
        })
    }

    fn on(&self) -> bool {
        self.began.is_some() || self.waiting.is_some()
    }

    /// Ends the hold that is on: what it kept is due.
    fn end(&mut self) {
        self.began = None;
        let pile = std::mem::take(&mut self.held);
        self.due.add(pile);
    }

    /// Ends what is over by now and begins what has started.
    fn settle(&mut self, now: DateTime<Utc>) {
        if self.last_now.is_some_and(|last| now < last - STEP_BACK) {
            // Every end lies further away than it did: better a summary too soon than too late.
            self.manual_until = None;
            self.released_at = self.released_at.map(|at| at.min(now));
            self.waiting = self
                .waiting
                .map(|at| at.map(|at| at.min(now + FIRST_ANSWER)));
            if self.began.is_some() {
                self.end();
            }
        }
        self.last_now = Some(now);
        if let Some(deadline) = self.waiting {
            if deadline.is_none_or(|deadline| now < deadline) {
                return;
            }
            self.waiting = None;
        }
        self.end_if_too_long(now);
        // A hold by hand that outlasted its meeting is not named after it.
        if let (Some(manual), Some(meeting)) = (self.manual_until, &self.meeting) {
            if meeting.until <= now && manual > meeting.until {
                self.held.meeting = None;
            }
        }
        self.manual_until = self.manual_until.filter(|until| *until > now);
        let meeting = self.meeting_runs(now);
        if meeting || self.manual_until.is_some() {
            self.began.get_or_insert(now);
            // By hand only, it has no meeting's title.
            let title = self.meeting.as_ref().filter(|_| meeting);
            self.held.meeting = title.map(|m| m.title.clone());
        } else if self.began.is_some() || !self.held.is_empty() {
            self.end();
        }
    }

    fn end_if_too_long(&mut self, now: DateTime<Utc>) {
        if self.began.is_some_and(|began| now >= began + LONGEST_HOLD) {
            self.manual_until = None;
            self.end();
        }
    }

    fn answer(&self, now: DateTime<Utc>) -> Hold {
        if !self.on() {
            return Hold::default();
        }
        let meeting = self.meeting.as_ref().filter(|_| self.meeting_runs(now));
        let manual = self.manual_until.filter(|until| *until > now);
        let reason = match (meeting, manual) {
            (None, Some(_)) => HoldReason::Manual,
            _ => HoldReason::Meeting,
        };
        let waited_for = self.waiting.map(|at| at.unwrap_or(now + FIRST_ANSWER));
        let until = meeting.map(|m| m.until).max(manual).or(waited_for);
        let cap = self.began.map(|began| began + LONGEST_HOLD);
        Hold {
            on: true,
            reason: Some(reason),
            until: until.map(|until| cap.map_or(until, |cap| until.min(cap))),
            held: self.held.count() + self.due.count(),
        }
    }

    fn save(&mut self, file: &Path) -> std::io::Result<()> {
        let mut saved = Saved {
            manual_until: self.manual_until,
            began: self.began,
            released_at: self.released_at,
            unreadable: self.due.unreadable || self.held.unreadable,
            ..Saved::default()
        };
        for pile in [&self.due, &self.held] {
            saved.kept.extend(pile.kept.iter().map(|k| {
                let mut k = k.clone();
                if k.kind == NoticeKind::MeetingSoon {
                    k.title = None;
                }
                k
            }));
            for (kind, n) in &pile.more {
                *saved.more.entry(*kind).or_default() += n;
            }
        }
        let text = serde_json::to_vec(&saved)?;
        if text == self.written {
            return Ok(());
        }
        if let Err(e) = super::own_file::write(file, &text) {
            // Once, until it works again.
            if !self.failing {
                tracing::warn!(
                    "{} is not written, so notices are not held: {e}",
                    file.display()
                );
            }
            self.failing = true;
            return Err(e);
        }
        self.failing = false;
        self.written = text;
        Ok(())
    }

    /// For what is not a new notice: a file that is behind makes a summary come twice at worst.
    fn keep_file(&mut self, file: &Path) {
        // `save` has said what is wrong.
        let _ = self.save(file);
    }
}

struct Gate {
    state: Mutex<State>,
    file: PathBuf,
    /// Core's `clock_ahead`, set at the start.
    clock: OnceLock<Arc<AtomicI64>>,
    /// Asks the loop for a tick.
    wake: tokio::sync::Notify,
    /// A summary is on its way.
    sending: AtomicBool,
}

/// Says that the summary is on its way no more, however the sending ends.
struct Sending<'a>(&'a AtomicBool);

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Gate {
    fn now(&self) -> DateTime<Utc> {
        let ahead = self.clock.get().map_or(0, |c| c.load(Ordering::SeqCst));
        Utc::now() + TimeDelta::seconds(ahead)
    }

    /// Also after a panic elsewhere: what is held must still come out.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The state, with what is over by now ended and written down.
    fn settled(&self) -> (MutexGuard<'_, State>, DateTime<Utc>) {
        let mut state = self.lock();
        let now = self.now();
        state.settle(now);
        state.keep_file(&self.file);
        (state, now)
    }
}

impl NoticeGate for Gate {
    fn keeps(&self, event: &Event) -> bool {
        let Event::Notice {
            kind,
            title,
            session_id,
            ..
        } = event
        else {
            return false;
        };
        let (mut state, now) = self.settled();
        self.wake.notify_one();
        if !state.on() {
            return false;
        }
        let counted = state.held.kept.len() + state.due.kept.len() >= MOST_KEPT;
        if counted {
            *state.held.more.entry(*kind).or_default() += 1;
        } else {
            state.held.kept.push(Kept {
                kind: *kind,
                session_id: session_id.clone(),
                title: Some(title.clone()),
                at: now,
            });
        }
        if state.save(&self.file).is_ok() {
            return true;
        }
        // Noise, never silence: what cannot be written down is sent.
        if !counted {
            state.held.kept.pop();
        } else if let Some(n) = state.held.more.get_mut(kind) {
            *n -= 1;
            state.held.more.retain(|_, n| *n > 0);
        }
        false
    }
}

/// What the hold keeps (the field `Engine.hold`).
pub(crate) struct Holder {
    gate: Arc<Gate>,
}

impl Holder {
    pub(crate) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join(FILE);
        let (saved, problem) = super::own_file::read_or_say::<Saved>(&file);
        // Without a file there is nothing to write until something is held.
        let written = match problem.is_none() && !file.exists() {
            true => serde_json::to_vec(&Saved::default()).unwrap_or_default(),
            false => Vec::new(),
        };
        let state = State {
            written,
            manual_until: saved.manual_until,
            began: saved.began,
            released_at: saved.released_at,
            held: Pile {
                kept: saved.kept,
                more: saved.more,
                unreadable: saved.unreadable || problem.is_some(),
                meeting: None,
            },
            ..State::default()
        };
        Self {
            gate: Arc::new(Gate {
                state: Mutex::new(state),
                file,
                clock: OnceLock::new(),
                wake: Default::default(),
                sending: AtomicBool::new(false),
            }),
        }
    }
}

/// Ends the holds that are over, and sends the summaries that wait for somebody to hear them.
/// The time the calendar has for its first answer counts from this call.
pub(crate) fn hold_loop(engine: Arc<Engine>) -> impl std::future::Future<Output = ()> {
    let gate = engine.hold.gate.clone();
    {
        let mut state = gate.lock();
        if state.waiting == Some(None) {
            state.waiting = Some(Some(gate.now() + FIRST_ANSWER));
        }
    }
    let stop = engine.stop.subscribe();
    run(engine, gate, stop)
}

async fn run(engine: Arc<Engine>, gate: Arc<Gate>, mut stop: watch::Receiver<bool>) {
    loop {
        engine.hold_tick();
        let soon = {
            let state = gate.lock();
            let held = if state.on() {
                state.held.count() + state.due.count()
            } else {
                0
            };
            state.waiting.is_some() || !state.due.is_empty() || state.told.held != held
        };
        let wait = std::time::Duration::from_secs(if soon { 1 } else { 15 });
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            // Not at once again: a burst of notices is one `hold_changed`.
            _ = gate.wake.notified() => {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
            _ = stop.changed() => return,
        }
    }
}

/// The body of the summary. `waits` says whether an agent waits for the owner now.
fn summary_body(pile: &Pile, waits: impl Fn(&str) -> bool) -> String {
    let of_kind = |kind: Option<NoticeKind>| -> BTreeSet<&str> {
        pile.kept
            .iter()
            .filter(|k| kind.is_none_or(|kind| k.kind == kind))
            .filter_map(|k| k.session_id.as_deref())
            .collect()
    };
    let mut waiting = of_kind(None);
    waiting.retain(|id| waits(id));
    let mut finished = of_kind(Some(NoticeKind::AgentFinished));
    finished.retain(|id| !waiting.contains(id));
    let failed = of_kind(Some(NoticeKind::AgentFailed));
    let mut counts = Vec::new();
    match waiting.len() {
        0 => {}
        1 => counts.push("1 agent waits for you".to_string()),
        n => counts.push(format!("{n} agents wait for you")),
    }
    if !finished.is_empty() {
        counts.push(format!("{} finished", finished.len()));
    }
    if !failed.is_empty() {
        counts.push(format!("{} failed", failed.len()));
    }

    // The newest of each kind and session, in the order they came.
    let mut seen = BTreeSet::new();
    let mut named = Vec::new();
    let mut unnamed: u32 = pile.more.values().sum();
    for kept in pile.kept.iter().rev() {
        let about_an_agent = matches!(
            kept.kind,
            NoticeKind::WaitingOnYou | NoticeKind::AgentFinished | NoticeKind::AgentFailed
        );
        if about_an_agent && kept.session_id.is_some() {
            continue;
        }
        let Some(title) = kept.title.as_deref() else {
            unnamed += 1;
            continue;
        };
        // Without a session the title tells them apart: two sources are two notices.
        let apart = kept.session_id.is_none().then_some(title);
        if seen.insert((kept.kind, kept.session_id.as_deref(), apart)) {
            named.push(title);
        }
    }
    named.reverse();

    let body = |shown: usize| {
        let mut sentences = Vec::new();
        if !counts.is_empty() {
            sentences.push(format!("{}.", counts.join(", ")));
        }
        let rest = (named.len() - shown) as u32 + unnamed;
        let mut also: Vec<String> = named[..shown].iter().map(|t| t.to_string()).collect();
        match rest {
            0 => {}
            n if shown == 0 => also.push(format!("{n} more")),
            n => also.push(format!("and {n} more")),
        }
        if !also.is_empty() {
            sentences.push(format!("Also: {}.", also.join("; ")));
        }
        if pile.unreadable {
            sentences.push("Some held notifications could not be read.".to_string());
        }
        if sentences.is_empty() {
            sentences.push("Nothing waits for you any more.".to_string());
        }
        sentences.join(" ")
    };
    let mut shown = named.len().min(MOST_NAMED);
    loop {
        let text = body(shown);
        if shown == 0 || text.chars().count() <= LONGEST_SUMMARY {
            return text.chars().take(LONGEST_SUMMARY).collect();
        }
        shown -= 1;
    }
}

impl Engine {
    pub fn hold_get(&self) -> Hold {
        let gate = &self.hold.gate;
        let (state, now) = gate.settled();
        if !state.due.is_empty() {
            gate.wake.notify_one();
        }
        state.answer(now)
    }

    /// Holds by hand; a second call sets a new end.
    pub fn hold_start(&self, minutes: u32) -> ApiResult {
        if !(1..=240).contains(&minutes) {
            return Err(invalid("minutes must be 1 to 240"));
        }
        {
            let (mut state, now) = self.hold.gate.settled();
            state.manual_until = Some(now + TimeDelta::minutes(minutes.into()));
            state.settle(now);
            state.keep_file(&self.hold.gate.file);
        }
        self.hold_tick();
        to_value(&self.hold_get())
    }

    /// "Show them now".
    pub fn hold_release(&self) -> ApiResult {
        {
            let (mut state, now) = self.hold.gate.settled();
            state.manual_until = None;
            state.released_at = Some(now);
            state.waiting = None;
            state.settle(now);
            state.keep_file(&self.hold.gate.file);
        }
        self.hold_tick();
        to_value(&self.hold_get())
    }

    /// From the calendar loop: `Some` begins or prolongs a hold, `None` ends the calendar's part.
    /// Never called between a start of Core and the end of the first round: a `None` then would
    /// send the summary in the middle of a meeting that is not known yet.
    pub fn hold_set_meeting(&self, meeting: Option<MeetingHold>) {
        {
            let gate = &self.hold.gate;
            let mut state = gate.lock();
            let now = gate.now();
            // A meeting that goes on keeps its hold, also when the end it had has just passed.
            let goes_on = matches!(
                (&state.meeting, &meeting),
                (Some(old), Some(new)) if new.starts <= old.until
            );
            if !goes_on {
                state.settle(now);
            }
            state.meeting = meeting;
            state.waiting = None;
            state.settle(now);
            state.keep_file(&gate.file);
        }
        self.hold_tick();
    }

    /// Ends what is over, sends what is due and tells the apps of a change.
    pub fn hold_tick(&self) {
        drop(self.hold.gate.settled());
        self.hold_send_due();
        self.hold_announce();
    }

    fn hold_send_due(&self) {
        let gate = &self.hold.gate;
        loop {
            // Nobody listens: it stays, in the file too.
            if self.bus.subscriber_count() == 0 {
                return;
            }
            let (pile, _sending) = {
                let state = gate.lock();
                if state.due.is_empty() || gate.sending.swap(true, Ordering::SeqCst) {
                    return;
                }
                (state.due.clone(), Sending(&gate.sending))
            };
            // Without the lock: a notice may be published meanwhile.
            let body = summary_body(&pile, |id| match self.store.get_session(id) {
                Ok(session) => session.is_some_and(|s| s.state == SessionState::WaitingOnMe),
                Err(_) => true,
            });
            let title = match &pile.meeting {
                Some(meeting) => format!("While you were in {meeting}"),
                None => "While notifications were held".to_string(),
            };
            let sent = self.bus.publish_past_gate(&Event::Notice {
                kind: NoticeKind::HoldSummary,
                title,
                body,
                session_id: None,
                connector: None,
                question_id: None,
            });
            let mut state = gate.lock();
            if !sent {
                return;
            }
            state.due.take_away(&pile);
            state.keep_file(&gate.file);
        }
    }

    fn hold_announce(&self) {
        let changed = {
            let mut state = self.hold.gate.lock();
            let now = self.hold.gate.now();
            let hold = state.answer(now);
            let told = &state.told;
            let count_may_be_said = state
                .told_at
                .is_none_or(|at| now - at >= COUNT_EVERY || now < at);
            let changed = (hold.on, hold.reason, hold.until) != (told.on, told.reason, told.until)
                || (hold.held != told.held && count_may_be_said);
            if changed {
                state.told = hold;
                state.told_at = Some(now);
            }
            changed
        };
        if changed {
            self.bus.publish(&Event::HoldChanged {});
        }
    }

    /// Once, at the start of Core, before anything can send a notice: sets the gate and takes up
    /// what was held before.
    pub(crate) fn hold_recover(&self) {
        let gate = &self.hold.gate;
        let _ = gate.clock.set(self.cfg.clock_ahead.clone());
        let calendar = self.calendar_has_accounts();
        {
            let mut state = gate.lock();
            let now = gate.now();
            state.began = state.began.map(|began| began.min(now));
            state.released_at = state.released_at.map(|at| at.min(now));
            // Longer than a hold by hand can be: the clock was set back.
            state.manual_until = state
                .manual_until
                .filter(|until| *until <= now + LONGEST_HOLD);
            // One that has had its time waits for no calendar.
            state.end_if_too_long(now);
            let was_holding =
                !state.held.is_empty() || state.began.is_some() || state.manual_until.is_some();
            if calendar && was_holding {
                state.waiting = Some(None);
            }
            state.settle(now);
            state.keep_file(&gate.file);
        }
        self.bus.set_gate(gate.clone());
    }
}
