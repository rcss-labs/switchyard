//! The rounds that ask AWS. They have a loop of their own: their times are not the other
//! sources'.
//!
//! What could not be asked settles nothing: an item goes only after a whole answer for its
//! profile and region, or for its account.

use super::connect::denied;
use crate::engine::Engine;
use chrono::{DateTime, NaiveTime, TimeDelta, Utc};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_intake::aws::{self as intake, Alarm, Anomaly, AskedProfile, Read};
use switchyard_proto::model::{ItemChip, Tone};
use switchyard_proto::{AwsSettings, Settings, SourceItem, SourceKind};
use switchyard_secrets::{AwsCli, AwsError, SsoLogin, SsoProfile};
use switchyard_store::{StoreError, StoredAnomaly, SETTLED};
use tokio::sync::{Notify, Semaphore};
use tokio::task::{spawn_blocking, JoinSet};
use tokio::time::Instant;

const COMMANDS_AT_ONCE: usize = 4;
/// Of those, what alarm rounds take at most: the cost check does not wait for a long one.
const ALARM_COMMANDS: usize = 3;
/// An alarm is listed once it has fired for this long.
const OLD_ENOUGH: TimeDelta = TimeDelta::minutes(2);
/// How long an alarm found without the tag is not asked about again.
const UNTAGGED_FOR: TimeDelta = TimeDelta::hours(1);
/// Between two cost questions about one account.
const COST_EVERY: TimeDelta = TimeDelta::hours(24);
/// How far back anomalies are asked for, and how long one stays after its last change.
const COST_KEPT: TimeDelta = TimeDelta::days(7);
const NEEDS_CLI: &str = "Switchyard needs the AWS CLI, version 2.";
const NO_COST_ANSWER: &str =
    "AWS did not answer the cost question. Switchyard asks again tomorrow.";
const ALARM: &str = "ALARM";
const ANOMALY: &str = "ANOMALY";
const OK_AGAIN: &str = "OK again";

pub(in crate::engine) struct Rounds {
    /// Held by the one alarm round that runs.
    alarm: Arc<tokio::sync::Mutex<()>>,
    cost: tokio::sync::Mutex<()>,
    /// Shared by both kinds of rounds.
    commands: Arc<Semaphore>,
    alarm_commands: Arc<Semaphore>,
    /// Held while anomalies are turned into items.
    applying: Mutex<()>,
    wake_alarms: Notify,
    wake_costs: Notify,
    known: Mutex<Known>,
}

impl Default for Rounds {
    fn default() -> Self {
        Self {
            alarm: Default::default(),
            cost: Default::default(),
            commands: Arc::new(Semaphore::new(COMMANDS_AT_ONCE)),
            alarm_commands: Arc::new(Semaphore::new(ALARM_COMMANDS)),
            applying: Default::default(),
            wake_alarms: Default::default(),
            wake_costs: Default::default(),
            known: Default::default(),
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
    /// When AWS last answered for the tags of an alarm, by ARN, counted in `tag_answers`.
    tag_turns: HashMap<String, u64>,
    tag_answers: u64,
    /// When the last alarm round began, and how long after that the next one is due.
    started: Option<(Instant, Duration)>,
    /// What could be listed at the last look: a changed file hides or brings back items.
    listable: Option<AwsShown>,
}

/// How long after the start of a round the next one is due, for `pairs` of profile and region.
fn round_every(pairs: usize) -> Duration {
    Duration::from_secs(12 * pairs as u64).max(Duration::from_secs(120))
}

/// What one round does not ask any more.
#[derive(Default)]
struct Ended {
    /// The tag key and value that an alarm round asks for.
    tag: (String, String),
    /// Logins, each with the profile that found it expired, when it was that.
    logins: HashMap<SsoLogin, Option<String>>,
    /// Profiles and regions that were silent or asked to slow down. Nothing there is settled.
    places: HashSet<(String, String)>,
}

type Round = Arc<Mutex<Ended>>;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Alarms,
    Costs,
}

/// Where the free question of who a profile is goes: no region of the owner's.
const NO_REGION: &str = "";

/// Runs one command, when a place is free and it is still wanted: the owner may have changed
/// the settings while it waited. `before` is run with the place held, just before the command;
/// without its yes nothing is run. `None`: not asked.
async fn ask<T: Send + 'static>(
    engine: Arc<Engine>,
    kind: Kind,
    round: Round,
    profile: SsoProfile,
    region: &str,
    before: impl FnOnce(&Engine) -> bool + Send,
    question: impl FnOnce(&AwsCli, &str) -> Result<T, AwsError> + Send + 'static,
) -> Option<Result<T, AwsError>> {
    let _of_alarms = match kind {
        Kind::Alarms => Some(engine.rounds.alarm_commands.clone().acquire_owned().await),
        Kind::Costs => None,
    };
    let place = engine.rounds.commands.clone().acquire_owned().await;
    let at = (profile.name.clone(), region.to_string());
    {
        let ended = round.lock().unwrap();
        if ended.logins.contains_key(&profile.login) || ended.places.contains(&at) {
            return None;
        }
    }
    if !engine.aws_wanted(kind)
        || !engine.aws_still_fits(kind, &round, &profile, region)
        || !before(&engine)
    {
        return None;
    }
    let cli = engine.aws_cli();
    let name = profile.name.clone();
    // The place stays taken for as long as the command runs, whoever still waits for it.
    let answer = spawn_blocking(move || {
        let _place = place;
        question(&cli, &name)
    });
    let answer = answer.await.unwrap_or(Err(AwsError::NoAnswer));
    let mut ended = round.lock().unwrap();
    match &answer {
        Err(AwsError::Expired) => {
            ended.logins.insert(profile.login, Some(profile.name));
        }
        Err(AwsError::NoAnswer | AwsError::Throttled) => {
            ended.places.insert(at);
        }
        _ => {}
    }
    Some(answer)
}

/// Why nobody answered, when that is what happened: an expired login is no answer either.
fn why_unreachable(errors: &[AwsError]) -> Option<&'static str> {
    let why: Option<Vec<&str>> = errors
        .iter()
        .filter(|error| **error != AwsError::Expired)
        .map(|error| match error {
            AwsError::Missing | AwsError::OldCli => Some(NEEDS_CLI),
            AwsError::NoAnswer => Some("AWS does not answer."),
            AwsError::Throttled => Some("AWS asked to slow down."),
            _ => None,
        })
        .collect();
    why.and_then(|all| all.first().copied())
}

/// What one profile and region answered.
struct Pair {
    profile: SsoProfile,
    region: String,
    /// `None`: not asked.
    alarms: Option<Result<Read<Alarm>, AwsError>>,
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

/// The accounts and regions whose items can be listed: what nothing asks about could never be
/// settled.
#[derive(Clone, PartialEq)]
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

impl Engine {
    pub(in crate::engine) fn aws_listable(&self, settings: &Settings) -> AwsShown {
        let (asked, cost_asked, regions) = self.aws_places(&settings.aws);
        let mut shown = AwsShown {
            alarms: HashSet::new(),
            costs: HashSet::new(),
        };
        if alarms_wanted(settings) {
            for profile in asked {
                for region in &regions {
                    let place = (profile.account_id.clone(), region.clone());
                    shown.alarms.insert(place);
                }
            }
        }
        if settings.aws.costs {
            shown.costs = cost_asked.into_iter().map(|p| p.account_id).collect();
        }
        shown
    }

    /// When the account of this profile, or the profile by its name, was last asked about
    /// costs: whichever is later.
    pub(in crate::engine) fn aws_cost_asked_at(
        &self,
        profile: &SsoProfile,
    ) -> Result<Option<DateTime<Utc>>, StoreError> {
        let account = self.store.cost_asked_at(&profile.account_id)?;
        Ok(account.max(self.store.cost_asked_at(&profile.name)?))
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
        self.aws_wake();
    }

    /// AWS was connected or the settings changed: the loop looks now.
    pub(in crate::engine) fn aws_wake(&self) {
        self.rounds.wake_alarms.notify_one();
        self.rounds.wake_costs.notify_one();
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
        if connected(&settings) {
            let listable = self.aws_listable(&settings);
            let before = {
                let mut known = self.rounds.known.lock().unwrap();
                known.listable.replace(listable.clone())
            };
            if before.is_some_and(|before| before != listable) {
                self.publish_unseen();
            }
        }
        if !connected(&settings) || !alarms_wanted(&settings) {
            self.rounds.known.lock().unwrap().started = Some((began, every(0)));
            return;
        }
        let profiles = self.aws_asked();
        let regions = self.aws_regions();
        {
            let mut known = self.rounds.known.lock().unwrap();
            known.started = Some((began, every(profiles.len() * regions.len())));
        }

        let round = Round::default();
        let tag = (settings.aws.tag_key.clone(), settings.aws.tag_value.clone());
        round.lock().unwrap().tag = tag;
        let mut answered = HashSet::new();
        let mut errors = Vec::new();
        self.try_expired(&profiles, &round, &mut answered, &mut errors)
            .await;

        let mut pairs = JoinSet::new();
        for profile in &profiles {
            for region in &regions {
                let engine = self.clone();
                let (profile, region) = (profile.clone(), region.clone());
                pairs.spawn(engine.ask_pair(settings.clone(), round.clone(), profile, region));
            }
        }
        let mut problems: HashMap<String, (Option<String>, bool)> = HashMap::new();
        while let Some(pair) = pairs.join_next().await {
            let Ok(pair) = pair else { continue };
            let (refused, ok) = problems.entry(pair.profile.name.clone()).or_default();
            let failed = pair.alarms.as_ref().and_then(|a| a.as_ref().err());
            let failed = failed.into_iter();
            for error in failed.chain(&pair.tag_errors) {
                if let AwsError::Denied(action) = error {
                    *refused = Some(denied(action));
                }
                if answered_by(error) {
                    answered.insert(pair.profile.login.clone());
                }
                errors.push(error.clone());
            }
            let Some(Ok(read)) = &pair.alarms else {
                continue;
            };
            *ok = true;
            answered.insert(pair.profile.login.clone());
            // An answer that no longer fits the settings is dropped, and settles nothing.
            if !self.aws_wanted(Kind::Alarms)
                || !self.aws_still_fits(Kind::Alarms, &round, &pair.profile, &pair.region)
            {
                continue;
            }
            let at = (pair.profile.name.clone(), pair.region.clone());
            let cut = round.lock().unwrap().places.contains(&at);
            if self.apply_alarms(&settings, &pair, read, cut) {
                self.publish_unseen();
            }
        }

        for (name, (refused, ok)) in problems {
            // Without an answer what was wrong still is.
            if refused.is_some() || ok {
                self.aws_profile_problem(&name, refused);
            }
        }
        self.tell_round(&round, &answered, &errors, true);
    }

    /// One profile of each expired login is tried, another one each time.
    async fn try_expired(
        &self,
        profiles: &[SsoProfile],
        round: &Round,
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
            let Some(answer) = self.identity(Kind::Alarms, round, profile).await else {
                continue;
            };
            match answer {
                Err(error) if !answered_by(&error) => {
                    let finder = (error == AwsError::Expired).then_some(name);
                    round.lock().unwrap().logins.insert(login, finder);
                    errors.push(error);
                }
                _ => {
                    self.rounds.known.lock().unwrap().expired.remove(&login);
                    answered.insert(login);
                }
            }
        }
    }

    async fn identity(
        &self,
        kind: Kind,
        round: &Round,
        profile: SsoProfile,
    ) -> Option<Result<String, AwsError>> {
        let question = |cli: &AwsCli, name: &str| cli.identity(name);
        ask(
            self.arc(),
            kind,
            round.clone(),
            profile,
            NO_REGION,
            |_| true,
            question,
        )
        .await
    }

    /// Whether the owner still wants this kind of question asked.
    fn aws_wanted(&self, kind: Kind) -> bool {
        let settings = self.settings();
        connected(&settings)
            && match kind {
                Kind::Alarms => alarms_wanted(&settings),
                Kind::Costs => settings.aws.costs,
            }
    }

    /// Whether the profile and region, and the tag of an alarm round, are still what the
    /// settings and the owner's file say.
    fn aws_still_fits(
        &self,
        kind: Kind,
        round: &Round,
        profile: &SsoProfile,
        region: &str,
    ) -> bool {
        let settings = self.settings().aws;
        let (asked, cost_asked, regions) = self.aws_places(&settings);
        match kind {
            Kind::Costs => cost_asked.contains(profile),
            Kind::Alarms => {
                let round = round.lock().unwrap();
                round.tag.0 == settings.tag_key
                    && round.tag.1 == settings.tag_value
                    && asked.contains(profile)
                    && (region == NO_REGION || regions.iter().any(|r| r == region))
            }
        }
    }

    /// What a round found of the logins, and whether anybody answered it.
    fn tell_round(
        &self,
        round: &Round,
        answered: &HashSet<SsoLogin>,
        errors: &[AwsError],
        of_everyone: bool,
    ) {
        let ended = std::mem::take(&mut round.lock().unwrap().logins);
        let why = match of_everyone && answered.is_empty() {
            true => why_unreachable(errors),
            false => None,
        };
        for login in answered.iter().filter(|l| !ended.contains_key(l)) {
            self.aws_login_works(login);
        }
        for (login, finder) in ended {
            let Some(profile) = finder else { continue };
            let new = {
                let mut known = self.rounds.known.lock().unwrap();
                let new = !known.expired.contains_key(&login);
                known.expired.entry(login.clone()).or_default();
                new
            };
            // Saying it again would count as an answer, and nobody gave one.
            if new || why.is_none() {
                self.aws_login_expired(&login, &profile);
            }
        }
        if let Some(why) = why {
            self.aws_unreachable(why);
        }
    }

    /// The firing alarms of one profile and region, and the tags of those that need it.
    async fn ask_pair(
        self: Arc<Self>,
        settings: Settings,
        round: Round,
        profile: SsoProfile,
        region: String,
    ) -> Pair {
        let there = region.clone();
        let alarms = ask(
            self.clone(),
            Kind::Alarms,
            round.clone(),
            profile.clone(),
            &region,
            |_| true,
            move |cli, name| {
                let answer = cli.firing(name, &there)?;
                intake::alarms(&answer).map_err(unreadable_answer)
            },
        )
        .await;
        let found = alarms.iter().flatten().flat_map(|read| &read.items);
        let mut wanted: Vec<&Alarm> = found
            .filter(|alarm| self.wants_tags(&settings, &profile, &region, alarm))
            .collect();
        // Those AWS did not get to come first: throttling must not hide the same ones for ever.
        {
            let known = self.rounds.known.lock().unwrap();
            wanted.sort_by_key(|alarm| known.tag_turns.get(&alarm.arn).copied().unwrap_or(0));
        }
        let mut tags = JoinSet::new();
        let mut tagged = HashMap::new();
        let mut tag_errors = Vec::new();
        let mut wanted = wanted.into_iter();
        loop {
            // No more than can run at once, so that they are asked in this order.
            while tags.len() < ALARM_COMMANDS {
                let Some(alarm) = wanted.next() else { break };
                let (arn, there) = (alarm.arn.clone(), region.clone());
                let (key, value) = (settings.aws.tag_key.clone(), settings.aws.tag_value.clone());
                let question = move |cli: &AwsCli, name: &str| {
                    let answer = cli.tags(name, &there, &arn)?;
                    let read = intake::has_tag(&answer, &key, &value).map_err(unreadable_answer)?;
                    // Not tagged is only known from a tag list that was read whole.
                    match (read.items.is_empty(), read.unreadable) {
                        (false, _) => Ok(true),
                        (true, 0) => Ok(false),
                        _ => Err(unreadable_answer(())),
                    }
                };
                let (engine, round, profile) = (self.clone(), round.clone(), profile.clone());
                let (arn, region) = (alarm.arn.clone(), region.clone());
                tags.spawn(async move {
                    let answer = ask(
                        engine,
                        Kind::Alarms,
                        round,
                        profile,
                        &region,
                        |_| true,
                        question,
                    );
                    (arn, answer.await)
                });
            }
            let Some(done) = tags.join_next().await else {
                break;
            };
            let Ok((arn, Some(answer))) = done else {
                continue;
            };
            if !matches!(answer, Err(AwsError::Throttled)) {
                let mut known = self.rounds.known.lock().unwrap();
                known.tag_answers += 1;
                let turn = known.tag_answers;
                known.tag_turns.insert(arn.clone(), turn);
            }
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
    fn apply_alarms(
        &self,
        settings: &Settings,
        pair: &Pair,
        read: &Read<Alarm>,
        cut: bool,
    ) -> bool {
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
            // Where AWS stopped answering nothing is settled.
            if cut && !tagged {
                continue;
            }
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
        if read.unreadable > 0 || cut {
            return changed;
        }
        let here = |arn: &str| place_of(arn) == Some((account.as_str(), region.as_str()));
        {
            let mut known = self.rounds.known.lock().unwrap();
            let kept = |arn: &String| !here(arn) || firing.contains(arn.as_str());
            known.first_seen.retain(|arn, _| kept(arn));
            known.untagged.retain(|arn, _| kept(arn));
            known.tag_turns.retain(|arn, _| kept(arn));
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
    pub async fn aws_cost_round(&self) {
        let _one_at_a_time = self.rounds.cost.lock().await;
        if !self.aws_wanted(Kind::Costs) {
            return;
        }
        let round = Round::default();
        let mut answered = HashSet::new();
        let mut errors = Vec::new();
        for profile in self.aws_cost_asked() {
            if !self.cost_due(&profile, self.now()) {
                continue;
            }
            let expired = {
                let known = self.rounds.known.lock().unwrap();
                known.expired.contains_key(&profile.login)
            };
            // The alarm rounds try an expired login, where there are any.
            if expired && alarms_wanted(&self.settings()) {
                continue;
            }
            // Free, and first: an expired login must not use up the day.
            let Some(answer) = self.identity(Kind::Costs, &round, profile.clone()).await else {
                continue;
            };
            match answer {
                Ok(_) => {}
                Err(AwsError::Denied(action)) => {
                    answered.insert(profile.login.clone());
                    self.aws_cost_problem(&profile.name, Some(denied(&action)));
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
            self.ask_costs(&round, profile).await;
            // Each profile's costs show as soon as they are read.
            self.aws_apply_amount();
        }
        // With alarms, their rounds are who finds that nobody answers.
        let alone = !alarms_wanted(&self.settings());
        self.tell_round(&round, &answered, &errors, alone);
        self.aws_apply_amount();
    }

    /// Whether the account was not asked in the last 24 hours. The account holds for every
    /// profile of it, and the name for the card's "Next". A time in the future, after the clock
    /// was set back, or one that cannot be read, is set to now: the next question comes a day
    /// later.
    fn cost_due(&self, profile: &SsoProfile, now: DateTime<Utc>) -> bool {
        let mut due = true;
        for key in [&profile.account_id, &profile.name] {
            match self.store.cost_asked_at(key) {
                Ok(None) => {}
                Ok(Some(asked)) if asked <= now => due &= now - asked >= COST_EVERY,
                _ => {
                    due = false;
                    if self.store.note_cost_question(key, now).is_err() {
                        tracing::warn!("the time of a cost question cannot be stored");
                    }
                }
            }
        }
        due
    }

    /// Run with the command's place held: the settings, the profile and the clock as they are
    /// now, and the time stored before the question is sent.
    fn note_cost_question(&self, profile: &SsoProfile) -> bool {
        let (_, chosen, _) = self.aws_places(&self.settings().aws);
        let now = self.now();
        if !chosen.contains(profile) || !self.cost_due(profile, now) {
            return false;
        }
        // Whatever follows, it is not sent again today.
        let stored = self
            .store
            .note_cost_question(&profile.account_id, now)
            .and_then(|()| self.store.note_cost_question(&profile.name, now));
        if stored.is_err() {
            tracing::warn!("AWS is not asked about costs, as the time cannot be stored");
        }
        stored.is_ok()
    }

    async fn ask_costs(&self, round: &Round, profile: SsoProfile) {
        let since = (self.now() - COST_KEPT).date_naive();
        let asked = profile.clone();
        let answer = ask(
            self.arc(),
            Kind::Costs,
            round.clone(),
            profile.clone(),
            NO_REGION,
            move |engine| engine.note_cost_question(&asked),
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
        let Some(answer) = answer else { return };
        let problem = match answer {
            Ok((found, whole)) => {
                if self.keep_anomalies(&profile.account_id, &found, whole, self.now()) {
                    self.publish_unseen();
                }
                None
            }
            Err(AwsError::Denied(action)) => Some(denied(&action)),
            Err(AwsError::Expired) => None,
            Err(AwsError::Other(_)) => Some("AWS refused the cost question.".into()),
            // The day is used up: the card says why nothing is new.
            Err(AwsError::NoAnswer | AwsError::Throttled) => Some(NO_COST_ANSWER.into()),
            // The entry says what is wrong with the `aws` command.
            Err(AwsError::Missing | AwsError::OldCli) => return,
        };
        self.aws_cost_problem(&profile.name, problem);
    }

    /// Stores an answer about `account`. One that AWS no longer gives stays until seven days
    /// after its last change, and only a whole answer takes one away. Whether an item went.
    fn keep_anomalies(
        &self,
        account: &str,
        found: &[Anomaly],
        whole: bool,
        now: DateTime<Utc>,
    ) -> bool {
        let _applying = self.rounds.applying.lock().unwrap();
        let mut old = match self.store.anomalies() {
            Ok(old) => old,
            Err(_) => {
                tracing::warn!("the unusual costs cannot be read");
                return false;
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
        // The seven days count only for what AWS no longer gives.
        if whole {
            rows.retain(|row| {
                now - row.last_change <= COST_KEPT || found.iter().any(|a| a.id == row.id)
            });
        }
        if self.store.save_anomalies(account, &rows).is_err() {
            tracing::warn!("the unusual costs cannot be stored");
            return false;
        }
        let mut changed = false;
        for gone in old.iter().filter(|o| !rows.iter().any(|r| r.id == o.id)) {
            let id = item_id(&format!("cost/{account}/{}", gone.id));
            if let Ok(Some(item)) = self.store.get_source_item(&id) {
                changed |= self.change_item(&item, |item| item.status = SETTLED.into());
            }
        }
        changed
    }

    /// Lists the known anomalies from the amount in the settings. It asks nothing.
    pub(in crate::engine) fn aws_apply_amount(&self) {
        let min = self.settings().aws.cost_min_usd;
        let (profiles, ..) = self.aws_places(&self.settings().aws);
        let name_of = |account: &str| {
            let found = profiles.iter().find(|p| p.account_id == account);
            found.map(|p| p.name.as_str())
        };
        let mut changed = false;
        {
            let _applying = self.rounds.applying.lock().unwrap();
            // Rows that cannot be read say nothing about which items have none.
            let Ok(rows) = self.store.anomalies() else {
                return;
            };
            let stored: HashSet<String> = rows
                .iter()
                .map(|row| item_id(&format!("cost/{}/{}", row.account, row.id)))
                .collect();
            for item in self.store.list_source_items().unwrap_or_default() {
                let without_a_row = item.source == SourceKind::Aws
                    && is_cost(&item)
                    && item.status != SETTLED
                    && !stored.contains(&item.id);
                if without_a_row {
                    changed |= self.change_item(&item, |item| item.status = SETTLED.into());
                }
            }
            for row in rows {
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
                // Twice what the owner last saw or dismissed is news again; after nothing,
                // a dollar is.
                let doubled = row.impact_seen_usd.is_some_and(|seen| {
                    let news = if seen > 0.0 { 2.0 * seen } else { 1.0 };
                    row.impact_usd >= news
                });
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
        // Only an amount that was shown was seen.
        let item = self.store.get_source_item(id).ok().flatten();
        if !item.is_some_and(|item| (self.listed())(&item)) {
            return;
        }
        if let Some((account, anomaly)) = cost.split_once('/') {
            // An item whose anomaly is gone has nothing to note.
            let _ = self.store.note_impact_seen(account, anomaly);
        }
    }

    /// One look for alarms: a round after a change of the settings, or when one is due.
    async fn aws_look_for_alarms(&self, last: &mut Option<AwsSettings>) {
        let settings = self.settings();
        if !connected(&settings) {
            *last = None;
            return;
        }
        let due = {
            let known = self.rounds.known.lock().unwrap();
            known
                .started
                .is_none_or(|(began, every)| began.elapsed() >= every)
        };
        if last.as_ref() != Some(&settings.aws) {
            *last = Some(settings.aws);
            self.aws_new_alarm_round().await;
        } else if due {
            self.aws_alarm_round().await;
        }
    }

    /// The same for costs, which wait for no alarm round.
    async fn aws_look_for_costs(&self, last: &mut Option<(AwsSettings, Instant)>) {
        let settings = self.settings();
        if !connected(&settings) {
            *last = None;
            return;
        }
        let every = self.cfg.aws_round_every;
        let every = every.unwrap_or_else(|| round_every(0));
        let due = last
            .as_ref()
            .is_none_or(|(seen, at)| *seen != settings.aws || at.elapsed() >= every);
        if due {
            *last = Some((settings.aws, Instant::now()));
            self.aws_cost_round().await;
        }
    }
}

/// Looks every second whether the settings changed or a round is due. While AWS is not
/// connected it waits to be woken, and reads nothing.
pub(in crate::engine) async fn aws_loop(engine: Arc<Engine>) {
    // For a test of connecting, which has no rounds.
    if engine.cfg.aws_round_every == Some(Duration::MAX) {
        return;
    }
    let look = engine.cfg.aws_round_every.unwrap_or(Duration::from_secs(1));
    let wait = async |woken: &Notify| {
        if engine.aws_connected() {
            tokio::select! {
                _ = tokio::time::sleep(look) => {}
                _ = woken.notified() => {}
            }
            true
        } else {
            woken.notified().await;
            false
        }
    };
    let alarms = async {
        let mut last = None;
        loop {
            // After a time without a connection the next round starts at once.
            if !wait(&engine.rounds.wake_alarms).await {
                last = None;
            }
            engine.aws_look_for_alarms(&mut last).await;
        }
    };
    let costs = async {
        let mut last = None;
        loop {
            if !wait(&engine.rounds.wake_costs).await {
                last = None;
            }
            engine.aws_look_for_costs(&mut last).await;
        }
    };
    tokio::join!(alarms, costs);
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
