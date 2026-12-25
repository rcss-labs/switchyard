//! The rounds that ask AWS. They have a loop of their own: their times are not the other
//! sources'.
//!
//! What could not be asked settles nothing: an item goes only after a whole answer for its
//! profile and region, or for its account.

use crate::engine::Engine;
use chrono::{DateTime, NaiveTime, TimeDelta, Utc};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_intake::aws::{self as intake, Alarm, Anomaly, AskedProfile, Read};
use switchyard_proto::model::{ItemChip, Tone};
use switchyard_proto::{Event, Settings, SourceItem, SourceKind};
use switchyard_secrets::{AwsCli, AwsError, SsoLogin, SsoProfile};
use switchyard_store::{StoredAnomaly, SETTLED};
use tokio::sync::{Notify, Semaphore};
use tokio::task::{spawn_blocking, JoinSet};
use tokio::time::Instant;

const COMMANDS_AT_ONCE: usize = 4;
/// An alarm is listed once it has fired for this long.
const OLD_ENOUGH: TimeDelta = TimeDelta::minutes(2);
/// How long an alarm found without the tag is not asked about again.
const UNTAGGED_FOR: TimeDelta = TimeDelta::hours(1);
/// Between two cost questions about one account.
const COST_EVERY: TimeDelta = TimeDelta::hours(24);
/// How far back anomalies are asked for, and how long one stays after its last change.
const COST_KEPT: TimeDelta = TimeDelta::days(7);
const NEEDS_CLI: &str = "Switchyard needs the AWS CLI, version 2.";
const ALARM: &str = "ALARM";
const ANOMALY: &str = "ANOMALY";
const OK_AGAIN: &str = "OK again";

/// What the rounds ask and tell while connecting is not built: a test sets it in place of the
/// functions of connect.rs.
#[doc(hidden)]
#[derive(Default)]
pub struct AwsStandIn {
    pub asked: Vec<SsoProfile>,
    pub cost_asked: Vec<SsoProfile>,
    pub regions: Vec<String>,
    /// What the rounds said, one line for each call.
    pub told: Vec<String>,
}

pub(in crate::engine) struct Rounds {
    /// Held by the one alarm round that runs.
    alarm: Arc<tokio::sync::Mutex<()>>,
    cost: tokio::sync::Mutex<()>,
    /// Shared by both kinds of rounds.
    commands: Arc<Semaphore>,
    /// Held while anomalies are turned into items.
    applying: Mutex<()>,
    wake: Notify,
    known: Mutex<Known>,
    stand_in: Mutex<Option<Arc<Mutex<AwsStandIn>>>>,
}

impl Default for Rounds {
    fn default() -> Self {
        Self {
            alarm: Default::default(),
            cost: Default::default(),
            commands: Arc::new(Semaphore::new(COMMANDS_AT_ONCE)),
            applying: Default::default(),
            wake: Default::default(),
            known: Default::default(),
            stand_in: Default::default(),
        }
    }
}

/// What the rounds remember while Core runs.
#[derive(Default)]
struct Known {
    /// Expired logins, each with how often it was tried since.
    expired: HashMap<SsoLogin, usize>,
    /// Since when an alarm without a time of its own is seen firing, by ARN.
    first_seen: HashMap<String, DateTime<Utc>>,
    /// Alarms without the tag, by ARN: when that was read, and for which tag.
    untagged: HashMap<String, (DateTime<Utc>, String, String)>,
    alarm_problems: HashMap<String, String>,
    cost_problems: HashMap<String, String>,
    /// When the last alarm round began, and how long after that the next one is due.
    started: Option<(Instant, Duration)>,
    profiles: Option<Vec<SsoProfile>>,
}

/// How long after the start of a round the next one is due, for `pairs` of profile and region.
fn round_every(pairs: usize) -> Duration {
    Duration::from_secs(12 * pairs as u64).max(Duration::from_secs(120))
}

/// The logins that are not asked any more in this round, each with the profile that found it
/// expired, when it was that.
type Dead = Arc<Mutex<HashMap<SsoLogin, Option<String>>>>;

/// Runs one command, when one of the few places is free. A login found expired is not asked
/// again in this round.
async fn ask<T: Send + 'static>(
    commands: Arc<Semaphore>,
    cli: AwsCli,
    dead: Dead,
    profile: SsoProfile,
    question: impl FnOnce(&AwsCli, &str) -> Result<T, AwsError> + Send + 'static,
) -> Result<T, AwsError> {
    let place = commands.acquire_owned().await;
    let place = place.map_err(|_| AwsError::NoAnswer)?;
    if dead.lock().unwrap().contains_key(&profile.login) {
        return Err(AwsError::Expired);
    }
    let name = profile.name.clone();
    // The place stays taken for as long as the command runs, whoever still waits for it.
    let answer = spawn_blocking(move || {
        let _place = place;
        question(&cli, &name)
    });
    let answer = answer.await.unwrap_or(Err(AwsError::NoAnswer));
    if matches!(answer, Err(AwsError::Expired)) {
        dead.lock()
            .unwrap()
            .insert(profile.login, Some(profile.name));
    }
    answer
}

/// What one profile and region answered.
struct Pair {
    profile: SsoProfile,
    region: String,
    alarms: Result<Read<Alarm>, AwsError>,
    /// Of the alarms whose tags were read: whether each has the tag, by ARN.
    tagged: HashMap<String, bool>,
    tag_errors: Vec<AwsError>,
}

/// Whether AWS answered with the login, whatever it said, so that the login works. Being told
/// to slow down does not count: a round of nothing else is one in which nobody answered.
fn answered_by(error: &AwsError) -> bool {
    matches!(error, AwsError::Denied(_) | AwsError::Other(_))
}

fn unreadable_answer<T>(_: T) -> AwsError {
    AwsError::Other("unreadable answer".into())
}

fn is_cost(item: &SourceItem) -> bool {
    item.external_id.starts_with("cost/")
}

/// The account and region in the ARN of an alarm.
fn place_of(arn: &str) -> Option<(&str, &str)> {
    let mut parts = arn.split(':').skip(3);
    let region = parts.next()?;
    Some((parts.next()?, region))
}

fn item_id(external_id: &str) -> String {
    format!("aws:{external_id}")
}

fn alarms_wanted(settings: &Settings) -> bool {
    settings.aws.alarms && !settings.aws.tag_key.is_empty()
}

fn connected(settings: &Settings) -> bool {
    settings.enabled_sources.contains(&SourceKind::Aws)
}

fn login_name(login: &SsoLogin) -> &str {
    match login {
        SsoLogin::Session(name) | SsoLogin::StartUrl(name) => name,
    }
}

/// The accounts and regions whose items can be listed: what nothing asks about could never be
/// settled.
pub(in crate::engine) struct AwsShown {
    alarms: HashSet<(String, String)>,
    costs: HashSet<String>,
}

impl AwsShown {
    pub(in crate::engine) fn shows(&self, item: &SourceItem) -> bool {
        if let Some(cost) = item.external_id.strip_prefix("cost/") {
            let account = cost.split('/').next().unwrap_or_default();
            return self.costs.contains(account);
        }
        place_of(&item.external_id).is_some_and(|(account, region)| {
            self.alarms
                .contains(&(account.to_string(), region.to_string()))
        })
    }
}

// What connect.rs answers and is told, or the test in its place.
impl Engine {
    #[doc(hidden)]
    pub fn aws_stand_in(&self, stand_in: Arc<Mutex<AwsStandIn>>) {
        *self.rounds.stand_in.lock().unwrap() = Some(stand_in);
    }

    fn standing_in<T>(&self, with: impl FnOnce(&mut AwsStandIn) -> T) -> Option<T> {
        let stand_in = self.rounds.stand_in.lock().unwrap().clone()?;
        let mut stand_in = stand_in.lock().unwrap();
        Some(with(&mut stand_in))
    }

    fn rounds_asked(&self) -> Vec<SsoProfile> {
        let asked = self.standing_in(|s| s.asked.clone());
        asked.unwrap_or_else(|| self.aws_asked())
    }

    fn rounds_cost_asked(&self) -> Vec<SsoProfile> {
        let asked = self.standing_in(|s| s.cost_asked.clone());
        asked.unwrap_or_else(|| self.aws_cost_asked())
    }

    fn rounds_regions(&self) -> Vec<String> {
        let regions = self.standing_in(|s| s.regions.clone());
        regions.unwrap_or_else(|| self.aws_regions())
    }

    fn tell_expired(&self, login: &SsoLogin, profile: &str) {
        let line = format!("expired {} {profile}", login_name(login));
        if self.standing_in(|s| s.told.push(line)).is_none() {
            self.aws_login_expired(login, profile);
        }
    }

    fn tell_works(&self, login: &SsoLogin) {
        let line = format!("works {}", login_name(login));
        if self.standing_in(|s| s.told.push(line)).is_none() {
            self.aws_login_works(login);
        }
    }

    /// What is wrong with a profile, of its alarms and of its costs.
    fn tell_problem(&self, profile: &str) {
        let problem = {
            let known = self.rounds.known.lock().unwrap();
            let alarm = known.alarm_problems.get(profile);
            alarm.or_else(|| known.cost_problems.get(profile)).cloned()
        };
        let line = problem.as_ref().map(|p| format!("problem {profile}: {p}"));
        let told = self.standing_in(|s| s.told.extend(line));
        if told.is_none() {
            self.aws_profile_problem(profile, problem);
        }
    }

    fn tell_unreachable(&self, why: &str) {
        let line = format!("unreachable {why}");
        if self.standing_in(|s| s.told.push(line)).is_none() {
            self.aws_unreachable(why);
        }
    }
}

impl Engine {
    pub(in crate::engine) fn aws_shown(&self, settings: &Settings) -> AwsShown {
        let mut shown = AwsShown {
            alarms: HashSet::new(),
            costs: HashSet::new(),
        };
        if alarms_wanted(settings) {
            let regions = self.rounds_regions();
            for profile in self.rounds_asked() {
                for region in &regions {
                    let place = (profile.account_id.clone(), region.clone());
                    shown.alarms.insert(place);
                }
            }
        }
        if settings.aws.costs {
            let asked = self.rounds_cost_asked();
            shown.costs = asked.into_iter().map(|p| p.account_id).collect();
        }
        shown
    }

    /// The owner saved the settings: known costs follow them at once, and a round starts soon.
    pub(in crate::engine) fn aws_settings_saved(&self, before: &Settings, after: &Settings) {
        if before.aws == after.aws && connected(before) == connected(after) {
            return;
        }
        if connected(after) {
            self.aws_apply_amount();
        }
        self.publish_unseen();
        self.rounds.wake.notify_one();
    }

    // ---- Alarms ----

    /// Starts a round of alarm checks, or waits for the one that runs.
    #[doc(hidden)]
    pub async fn aws_alarm_round(&self) {
        match self.rounds.alarm.clone().try_lock_owned() {
            Ok(turn) => self.run_alarm_round(turn).await,
            Err(_) => drop(self.rounds.alarm.lock().await),
        }
    }

    /// A round of its own, after the one that runs: the settings it goes by may have changed.
    async fn aws_new_alarm_round(&self) {
        let turn = self.rounds.alarm.clone().lock_owned().await;
        self.run_alarm_round(turn).await;
    }

    async fn run_alarm_round(&self, turn: tokio::sync::OwnedMutexGuard<()>) {
        let engine = self.arc();
        // Its own task: a caller that goes away does not end the round half done.
        let round = tokio::spawn(async move {
            let _turn = turn;
            engine.ask_alarms().await;
        });
        if round.await.is_err() {
            tracing::warn!("a round of AWS alarm checks ended early");
        }
    }

    async fn ask_alarms(self: Arc<Self>) {
        let settings = self.settings();
        let began = Instant::now();
        let every = |pairs| {
            self.cfg
                .aws_round_every
                .unwrap_or_else(|| round_every(pairs))
        };
        if !connected(&settings) || !alarms_wanted(&settings) {
            self.rounds.known.lock().unwrap().started = Some((began, every(0)));
            return;
        }
        let profiles = self.rounds_asked();
        let regions = self.rounds_regions();
        let changed = {
            let mut known = self.rounds.known.lock().unwrap();
            known.started = Some((began, every(profiles.len() * regions.len())));
            let before = known.profiles.replace(profiles.clone());
            before.is_some_and(|before| before != profiles)
        };
        if changed {
            self.bus.publish(&Event::ConnectorsChanged {});
        }

        let dead = Dead::default();
        let mut answered = HashSet::new();
        let mut errors = Vec::new();
        self.try_expired(&profiles, &dead, &mut answered, &mut errors)
            .await;

        let mut pairs = JoinSet::new();
        for profile in &profiles {
            if dead.lock().unwrap().contains_key(&profile.login) {
                continue;
            }
            for region in &regions {
                let engine = self.clone();
                let (profile, region) = (profile.clone(), region.clone());
                let dead = dead.clone();
                pairs.spawn(engine.ask_pair(settings.clone(), dead, profile, region));
            }
        }
        let mut problems: HashMap<String, (Option<String>, bool)> = HashMap::new();
        let mut items_changed = false;
        while let Some(pair) = pairs.join_next().await {
            let Ok(pair) = pair else { continue };
            let (denied, ok) = problems.entry(pair.profile.name.clone()).or_default();
            let failed = pair.alarms.as_ref().err().into_iter();
            for error in failed.chain(&pair.tag_errors) {
                if let AwsError::Denied(action) = error {
                    *denied = Some(format!("Not allowed: {action}."));
                }
                if answered_by(error) {
                    answered.insert(pair.profile.login.clone());
                }
                errors.push(error.clone());
            }
            if let Ok(read) = &pair.alarms {
                *ok = true;
                answered.insert(pair.profile.login.clone());
                items_changed |= self.apply_alarms(&settings, &pair, read);
            }
        }

        for (name, (denied, ok)) in problems {
            {
                let mut known = self.rounds.known.lock().unwrap();
                match denied {
                    Some(problem) => known.alarm_problems.insert(name.clone(), problem),
                    // Without an answer what was wrong still is.
                    None if ok => known.alarm_problems.remove(&name),
                    None => continue,
                };
            }
            self.tell_problem(&name);
        }
        self.tell_logins(&dead, answered.iter());
        if answered.is_empty() {
            self.tell_if_unreachable(&errors);
        }
        if items_changed {
            self.publish_unseen();
        }
    }

    /// One profile of each expired login is tried, another one each time.
    async fn try_expired(
        &self,
        profiles: &[SsoProfile],
        dead: &Dead,
        answered: &mut HashSet<SsoLogin>,
        errors: &mut Vec<AwsError>,
    ) {
        let tries: Vec<SsoProfile> = {
            let mut known = self.rounds.known.lock().unwrap();
            let expired = known.expired.iter_mut();
            expired
                .filter_map(|(login, tried)| {
                    let of_login: Vec<_> = profiles.iter().filter(|p| p.login == *login).collect();
                    let next = of_login.get(*tried % of_login.len().max(1))?;
                    *tried += 1;
                    Some((*next).clone())
                })
                .collect()
        };
        for profile in tries {
            let (login, name) = (profile.login.clone(), profile.name.clone());
            match self.identity(dead, profile).await {
                Err(error) if !answered_by(&error) => {
                    let finder = (error == AwsError::Expired).then_some(name);
                    dead.lock().unwrap().insert(login, finder);
                    errors.push(error);
                }
                _ => {
                    self.rounds.known.lock().unwrap().expired.remove(&login);
                    answered.insert(login);
                }
            }
        }
    }

    async fn identity(&self, dead: &Dead, profile: SsoProfile) -> Result<String, AwsError> {
        let commands = self.rounds.commands.clone();
        ask(
            commands,
            self.aws_cli(),
            dead.clone(),
            profile,
            |cli, name| cli.identity(name),
        )
        .await
    }

    fn tell_logins<'a>(&self, dead: &Dead, answered: impl Iterator<Item = &'a SsoLogin>) {
        let dead = std::mem::take(&mut *dead.lock().unwrap());
        for login in answered.filter(|login| !dead.contains_key(login)) {
            self.tell_works(login);
        }
        for (login, finder) in dead {
            let Some(profile) = finder else { continue };
            let mut known = self.rounds.known.lock().unwrap();
            known.expired.entry(login.clone()).or_default();
            drop(known);
            self.tell_expired(&login, &profile);
        }
    }

    /// Nothing answered, and only because AWS or the command could not be reached.
    fn tell_if_unreachable(&self, errors: &[AwsError]) {
        let why: Option<Vec<&str>> = errors
            .iter()
            .map(|error| match error {
                AwsError::Missing | AwsError::OldCli => Some(NEEDS_CLI),
                AwsError::NoAnswer => Some("AWS does not answer."),
                AwsError::Throttled => Some("AWS asked to slow down."),
                _ => None,
            })
            .collect();
        if let Some(why) = why.and_then(|all| all.first().copied()) {
            self.tell_unreachable(why);
        }
    }

    /// The firing alarms of one profile and region, and the tags of those that need it.
    async fn ask_pair(
        self: Arc<Self>,
        settings: Settings,
        dead: Dead,
        profile: SsoProfile,
        region: String,
    ) -> Pair {
        let commands = self.rounds.commands.clone();
        let cli = self.aws_cli();
        let there = region.clone();
        let alarms = ask(
            commands.clone(),
            cli.clone(),
            dead.clone(),
            profile.clone(),
            move |cli, name| {
                let answer = cli.firing(name, &there)?;
                intake::alarms(&answer).map_err(unreadable_answer)
            },
        )
        .await;
        let mut tags = JoinSet::new();
        for alarm in alarms.iter().flat_map(|read| &read.items) {
            if !self.wants_tags(&settings, &profile, &region, alarm) {
                continue;
            }
            let (arn, there) = (alarm.arn.clone(), region.clone());
            let (key, value) = (settings.aws.tag_key.clone(), settings.aws.tag_value.clone());
            let question = ask(
                commands.clone(),
                cli.clone(),
                dead.clone(),
                profile.clone(),
                move |cli, name| {
                    let answer = cli.tags(name, &there, &arn)?;
                    let read = intake::has_tag(&answer, &key, &value).map_err(unreadable_answer)?;
                    // Not tagged is only known from a tag list that was read whole.
                    match (read.items.is_empty(), read.unreadable) {
                        (false, _) => Ok(true),
                        (true, 0) => Ok(false),
                        _ => Err(unreadable_answer(())),
                    }
                },
            );
            let arn = alarm.arn.clone();
            tags.spawn(async move { (arn, question.await) });
        }
        let mut tagged = HashMap::new();
        let mut tag_errors = Vec::new();
        while let Some(answer) = tags.join_next().await {
            let Ok((arn, answer)) = answer else { continue };
            match answer {
                Ok(has) => {
                    tagged.insert(arn, has);
                }
                Err(error) => tag_errors.push(error),
            }
        }
        Pair {
            profile,
            region,
            alarms,
            tagged,
            tag_errors,
        }
    }

    /// Since when an alarm fires: as AWS says, else since a round first saw it.
    fn firing_since(&self, alarm: &Alarm) -> DateTime<Utc> {
        alarm.since.unwrap_or_else(|| {
            let mut known = self.rounds.known.lock().unwrap();
            let seen = known.first_seen.entry(alarm.arn.clone());
            *seen.or_insert_with(|| self.now())
        })
    }

    /// Every round for an alarm in the Inbox; for another one when it is old enough, and at
    /// most hourly once it is known to have no tag.
    fn wants_tags(
        &self,
        settings: &Settings,
        profile: &SsoProfile,
        region: &str,
        alarm: &Alarm,
    ) -> bool {
        if alarm.account_id != profile.account_id || alarm.region != region {
            return false;
        }
        let since = self.firing_since(alarm);
        match self.store.get_source_item(&item_id(&alarm.arn)) {
            Ok(Some(item)) if item.status != SETTLED => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
        if self.now() - since < OLD_ENOUGH {
            return false;
        }
        let known = self.rounds.known.lock().unwrap();
        let untagged = known.untagged.get(&alarm.arn);
        !untagged.is_some_and(|(at, key, value)| {
            let age = self.now() - *at;
            *key == settings.aws.tag_key
                && *value == settings.aws.tag_value
                && age >= TimeDelta::zero()
                && age < UNTAGGED_FOR
        })
    }

    /// Takes one answer into the store; whether an item changed.
    fn apply_alarms(&self, settings: &Settings, pair: &Pair, read: &Read<Alarm>) -> bool {
        let (account, region) = (&pair.profile.account_id, &pair.region);
        let mut changed = false;
        let mut firing = HashSet::new();
        for alarm in &read.items {
            if alarm.account_id != *account || alarm.region != *region {
                continue;
            }
            firing.insert(alarm.arn.as_str());
            let Some(tagged) = pair.tagged.get(&alarm.arn) else {
                continue;
            };
            {
                let mut known = self.rounds.known.lock().unwrap();
                if *tagged {
                    known.untagged.remove(&alarm.arn);
                } else {
                    let tag = &settings.aws;
                    let read_as = (self.now(), tag.tag_key.clone(), tag.tag_value.clone());
                    known.untagged.insert(alarm.arn.clone(), read_as);
                }
            }
            changed |= self.keep_alarm(alarm, &pair.profile.name, *tagged);
        }
        // Without the whole list nothing is known to be gone.
        if read.unreadable > 0 {
            return changed;
        }
        let here = |arn: &str| place_of(arn) == Some((account.as_str(), region.as_str()));
        {
            let mut known = self.rounds.known.lock().unwrap();
            let kept = |arn: &String| !here(arn) || firing.contains(arn.as_str());
            known.first_seen.retain(|arn, _| kept(arn));
            known.untagged.retain(|arn, _| kept(arn));
        }
        for item in self.store.list_source_items().unwrap_or_default() {
            let gone = item.source == SourceKind::Aws
                && !is_cost(&item)
                && here(&item.external_id)
                && !firing.contains(item.external_id.as_str());
            if !gone {
                continue;
            }
            changed |= self.change_item(&item, |item| {
                item.status = SETTLED.into();
                if let Some(detail) = &mut item.detail {
                    detail.chips = vec![ItemChip {
                        text: OK_AGAIN.into(),
                        tone: Tone::Good,
                    }];
                }
            });
        }
        changed
    }

    /// One firing alarm whose tags were read.
    fn keep_alarm(&self, alarm: &Alarm, profile: &str, tagged: bool) -> bool {
        let since = self.firing_since(alarm);
        let old_enough = self.now() - since >= OLD_ENOUGH;
        let fresh = intake::alarm_item(alarm, profile, since);
        let old = match self.store.get_source_item(&fresh.id) {
            Ok(old) => old,
            Err(_) => {
                tracing::warn!("an AWS alarm is left as it is, as its item cannot be read");
                return false;
            }
        };
        let Some(old) = old else {
            return tagged && old_enough && self.add_item(&fresh);
        };
        if !tagged {
            return old.status != SETTLED
                && self.change_item(&old, |item| item.status = SETTLED.into());
        }
        if old.status == SETTLED && !old_enough {
            return false;
        }
        // It fires again: a later time than the one the item has, or one after it was gone.
        let again = old_enough
            && match alarm.since {
                Some(since) => since > old.updated_at,
                None => old.status == SETTLED,
            };
        let over = again && old.session_id.as_deref().is_some_and(|id| self.is_over(id));
        self.change_item(&old, |item| {
            item.title = fresh.title;
            item.body = fresh.body;
            item.url = fresh.url;
            item.detail = fresh.detail;
            item.status = ALARM.into();
            if again {
                item.updated_at = fresh.updated_at;
                item.seen = false;
                item.dismissed = false;
                item.changes.clear();
            }
            // One linked meanwhile stays.
            if over && item.session_id == old.session_id {
                item.session_id = None;
            }
        })
    }

    fn is_over(&self, session_id: &str) -> bool {
        match self.store.get_session(session_id) {
            Ok(session) => session.is_none_or(|s| s.ended_at.is_some()),
            Err(_) => false,
        }
    }

    fn add_item(&self, item: &SourceItem) -> bool {
        let added = self.store.upsert_source_item(item);
        if added.is_err() {
            tracing::warn!("an AWS item cannot be stored");
        }
        added.is_ok()
    }

    fn change_item(&self, old: &SourceItem, change: impl FnOnce(&mut SourceItem)) -> bool {
        match self.store.update_source_item(&old.id, change) {
            Ok(new) => new != *old,
            Err(_) => {
                tracing::warn!("an AWS item cannot be changed");
                false
            }
        }
    }

    // ---- Costs ----

    /// Asks about the costs of each account that was not asked in the last 24 hours.
    #[doc(hidden)]
    pub async fn aws_cost_round(&self, now: DateTime<Utc>) {
        let _one_at_a_time = self.rounds.cost.lock().await;
        let settings = self.settings();
        if !connected(&settings) || !settings.aws.costs {
            return;
        }
        let dead = Dead::default();
        let mut answered = HashSet::new();
        let mut errors = Vec::new();
        for profile in self.rounds_cost_asked() {
            if !self.cost_due(&profile, now) || dead.lock().unwrap().contains_key(&profile.login) {
                continue;
            }
            let expired = {
                let known = self.rounds.known.lock().unwrap();
                known.expired.contains_key(&profile.login)
            };
            // The alarm rounds try an expired login, where there are any.
            if expired && alarms_wanted(&settings) {
                continue;
            }
            // Free, and first: an expired login must not use up the day.
            match self.identity(&dead, profile.clone()).await {
                Ok(_) => {}
                Err(AwsError::Denied(action)) => {
                    answered.insert(profile.login.clone());
                    self.cost_problem(&profile.name, Some(format!("Not allowed: {action}.")));
                    continue;
                }
                Err(error) => {
                    errors.push(error);
                    continue;
                }
            }
            if expired {
                let mut known = self.rounds.known.lock().unwrap();
                known.expired.remove(&profile.login);
            }
            answered.insert(profile.login.clone());
            // Stored before the question is sent: whatever follows, it is not sent again today.
            let stored = self
                .store
                .note_cost_question(&profile.account_id, now)
                .and_then(|()| self.store.note_cost_question(&profile.name, now));
            if stored.is_err() {
                tracing::warn!("AWS is not asked about costs, as the time cannot be stored");
                continue;
            }
            self.ask_costs(&dead, profile, now).await;
            self.bus.publish(&Event::ConnectorsChanged {});
        }
        self.tell_logins(&dead, answered.iter());
        if answered.is_empty() && !alarms_wanted(&settings) {
            self.tell_if_unreachable(&errors);
        }
        self.aws_apply_amount();
    }

    /// Whether the account was not asked in the last 24 hours. A time in the future, after the
    /// clock was set back, counts as just asked; one that cannot be read does, too. The account
    /// holds for every profile of it, and the name for the card's "Next".
    fn cost_due(&self, profile: &SsoProfile, now: DateTime<Utc>) -> bool {
        [&profile.account_id, &profile.name]
            .iter()
            .all(|key| match self.store.cost_asked_at(key) {
                Ok(asked) => asked.is_none_or(|asked| now - asked >= COST_EVERY),
                Err(_) => {
                    tracing::warn!("AWS is not asked about costs, as the last time is unknown");
                    false
                }
            })
    }

    fn cost_problem(&self, profile: &str, problem: Option<String>) {
        {
            let mut known = self.rounds.known.lock().unwrap();
            match problem {
                Some(problem) => known.cost_problems.insert(profile.to_string(), problem),
                None => known.cost_problems.remove(profile),
            };
        }
        self.tell_problem(profile);
    }

    async fn ask_costs(&self, dead: &Dead, profile: SsoProfile, now: DateTime<Utc>) {
        let since = (now - COST_KEPT).date_naive();
        let answer = ask(
            self.rounds.commands.clone(),
            self.aws_cli(),
            dead.clone(),
            profile.clone(),
            move |cli, name| {
                let answer = cli.anomalies(name, since)?;
                let read = intake::anomalies(&answer).map_err(unreadable_answer)?;
                // Only one page is read: with more of them the answer is not whole.
                let more = serde_json::from_str::<serde_json::Value>(&answer)
                    .is_ok_and(|a| !a["NextPageToken"].is_null());
                let whole = !more && read.unreadable == 0;
                Ok((read.items, whole))
            },
        )
        .await;
        let problem = match answer {
            Ok((found, whole)) => {
                self.keep_anomalies(&profile.account_id, &found, whole, now);
                None
            }
            Err(AwsError::Denied(action)) => Some(format!("Not allowed: {action}.")),
            Err(AwsError::Other(_)) => Some("AWS refused the cost question.".into()),
            // Says nothing about what the profile may do.
            Err(_) => return,
        };
        self.cost_problem(&profile.name, problem);
    }

    /// Stores an answer about `account`. One that AWS no longer gives stays until seven days
    /// after its last change, and only a whole answer takes one away.
    fn keep_anomalies(&self, account: &str, found: &[Anomaly], whole: bool, now: DateTime<Utc>) {
        let _applying = self.rounds.applying.lock().unwrap();
        let mut old = match self.store.anomalies() {
            Ok(old) => old,
            Err(_) => {
                tracing::warn!("the unusual costs cannot be read");
                return;
            }
        };
        old.retain(|row| row.account == account);
        let new = found.iter().filter_map(|anomaly| {
            let changed = anomaly.end.unwrap_or(anomaly.start);
            Some(StoredAnomaly {
                id: anomaly.id.clone(),
                account: account.into(),
                impact_usd: anomaly.impact_usd,
                impact_seen_usd: None,
                last_change: changed.and_time(NaiveTime::MIN).and_utc(),
                data: serde_json::to_string(anomaly).ok()?,
            })
        });
        let mut rows: Vec<StoredAnomaly> = old
            .iter()
            .filter(|row| !found.iter().any(|anomaly| anomaly.id == row.id))
            .cloned()
            .chain(new)
            .collect();
        if whole {
            rows.retain(|row| now - row.last_change <= COST_KEPT);
        }
        if self.store.save_anomalies(account, &rows).is_err() {
            tracing::warn!("the unusual costs cannot be stored");
            return;
        }
        for gone in old.iter().filter(|o| !rows.iter().any(|r| r.id == o.id)) {
            let id = item_id(&format!("cost/{account}/{}", gone.id));
            if let Ok(Some(item)) = self.store.get_source_item(&id) {
                self.change_item(&item, |item| item.status = SETTLED.into());
            }
        }
    }

    /// Lists the known anomalies from the amount in the settings. It asks nothing.
    pub(in crate::engine) fn aws_apply_amount(&self) {
        let min = self.settings().aws.cost_min_usd;
        let profiles = self.rounds_asked();
        let name_of = |account: &str| {
            let found = profiles.iter().find(|p| p.account_id == account);
            found.map(|p| p.name.as_str())
        };
        let mut changed = false;
        {
            let _applying = self.rounds.applying.lock().unwrap();
            for row in self.store.anomalies().unwrap_or_default() {
                let Some(profile) = name_of(&row.account) else {
                    continue;
                };
                let Ok(anomaly) = serde_json::from_str::<Anomaly>(&row.data) else {
                    continue;
                };
                let asked = AskedProfile {
                    profile: profile.into(),
                    account_id: row.account.clone(),
                };
                let spent = anomaly.account().and_then(name_of);
                let fresh = intake::anomaly_item(&anomaly, &asked, spent);
                let shown = row.impact_usd >= min;
                // Twice what the owner last saw or dismissed is news again.
                let doubled = row
                    .impact_seen_usd
                    .is_some_and(|seen| seen > 0.0 && row.impact_usd >= 2.0 * seen);
                match self.store.get_source_item(&fresh.id) {
                    Ok(None) if shown => changed |= self.add_item(&fresh),
                    Ok(Some(old)) => {
                        changed |= self.change_item(&old, |item| {
                            item.title = fresh.title;
                            item.body = fresh.body;
                            item.url = fresh.url;
                            item.detail = fresh.detail;
                            item.updated_at = fresh.updated_at;
                            item.status = if shown { ANOMALY } else { SETTLED }.into();
                            if doubled && (item.seen || item.dismissed) {
                                item.seen = false;
                                item.dismissed = false;
                            }
                        });
                    }
                    _ => {}
                }
            }
        }
        if changed {
            self.publish_unseen();
        }
    }

    /// The owner saw or dismissed this item: of a cost, that is the amount to double.
    pub(in crate::engine) fn aws_seen(&self, id: &str) {
        let Some(cost) = id.strip_prefix("aws:cost/") else {
            return;
        };
        if let Some((account, anomaly)) = cost.split_once('/') {
            // An item whose anomaly is gone has nothing to note.
            let _ = self.store.note_impact_seen(account, anomaly);
        }
    }

    /// One look of the loop.
    async fn aws_look(&self, last: &mut Option<switchyard_proto::model::AwsSettings>) {
        let settings = self.settings();
        if !connected(&settings) {
            *last = None;
            return;
        }
        let changed = last.as_ref() != Some(&settings.aws);
        let due = {
            let known = self.rounds.known.lock().unwrap();
            known
                .started
                .is_none_or(|(began, every)| began.elapsed() >= every)
        };
        if changed {
            *last = Some(settings.aws);
            self.aws_new_alarm_round().await;
        } else if due {
            self.aws_alarm_round().await;
        } else {
            return;
        }
        self.aws_cost_round(self.now()).await;
    }
}

/// Looks every second whether AWS was connected or the settings changed, or a round is due.
pub(in crate::engine) async fn aws_loop(engine: Arc<Engine>) {
    let look = engine.cfg.aws_round_every.unwrap_or(Duration::from_secs(1));
    let mut last = None;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(look) => {}
            _ = engine.rounds.wake.notified() => {}
        }
        engine.aws_look(&mut last).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_is_due_after_two_minutes_or_twelve_seconds_for_each_pair() {
        for (pairs, seconds) in [(0, 120), (10, 120), (12, 144), (30, 360)] {
            assert_eq!(round_every(pairs), Duration::from_secs(seconds), "{pairs}");
        }
    }
}
