//! Which SSO profiles there are, connecting AWS, and what is known of the logins.
//!
//! There is no token. What is kept is whether the owner connected, which logins expired and what
//! is wrong with a profile; the profiles themselves are read from the owner's file each time,
//! which is never written.

use crate::dispatch::Conn;
use crate::engine::connectors::cancelled;
use crate::engine::*;
use chrono::TimeDelta;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use switchyard_proto::{
    AwsProfile, AwsProfiles, AwsSettings, ConnectorState, ConnectorStatus, NoticeKind, SourceKind,
};
use switchyard_runner::caller;
use switchyard_secrets::{sso_profiles, AwsCli, AwsError, SsoLogin, SsoProfile};

const NAME: &str = "aws";
const EXPIRED: &str = "The SSO login is expired.";
const NO_PROFILE: &str = "No SSO profile found. Run `aws configure sso`.";
const NONE_ON: &str = "No SSO profile is on.";
const NEEDS_CLI: &str = "Switchyard needs the AWS CLI, version 2.";
const SILENT: &str = "AWS cannot be reached: it did not answer.";
const AT_ONCE: usize = 4;
/// $0.01 for one question a day, in cents a month.
const CENTS_A_MONTH: usize = 30;

/// What is stored of AWS, so that it is there right after a start; no secret.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    connected: bool,
    /// The expired logins, each with the profile that found it out, for the command.
    expired: BTreeMap<String, String>,
    /// What is wrong with a profile.
    problems: BTreeMap<String, String>,
    /// The profiles that SSO itself refused: nothing can be asked with them.
    barred: BTreeSet<String>,
    unreachable: Option<String>,
    checked_at: Option<DateTime<Utc>>,
    worked_at: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct Inner {
    kept: Kept,
    /// Counts the disconnects, so that an answer asked before one is dropped.
    generation: u64,
}

pub(in crate::engine) struct AwsState {
    file: PathBuf,
    inner: Mutex<Inner>,
    /// The entry, without its times, and the answer of `aws.profiles` that the apps last heard
    /// of.
    told: Mutex<Option<(ConnectorStatus, AwsProfiles)>>,
}

impl AwsState {
    pub(in crate::engine) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("aws.json");
        let kept = std::fs::read(&file)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        Self {
            file,
            inner: Mutex::new(Inner {
                kept,
                generation: 0,
            }),
            told: Mutex::new(None),
        }
    }

    fn save(&self, kept: &Kept) {
        let new = self.file.with_extension("json.new");
        let written = serde_json::to_vec(kept)
            .map_err(std::io::Error::other)
            .and_then(|text| std::fs::write(&new, text))
            .and_then(|()| std::fs::rename(&new, &self.file));
        if let Err(e) = written {
            tracing::warn!("cannot remember what is known of AWS: {e}");
        }
    }
}

fn login_key(login: &SsoLogin) -> String {
    match login {
        SsoLogin::Session(name) => format!("session:{name}"),
        SsoLogin::StartUrl(url) => format!("url:{url}"),
    }
}

/// Quoted for a shell where the name needs it.
fn login_command(profile: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.@:/+=,".contains(c);
    match profile.chars().all(plain) {
        true => format!("aws sso login --profile {profile}"),
        false => format!(
            "aws sso login --profile '{}'",
            profile.replace('\'', r"'\''")
        ),
    }
}

/// Whether each profile, in the same order, is on. At most one of an account is: the first that
/// the owner switched on; without one, the first, unless the owner switched it off.
fn switched_on(profiles: &[SsoProfile], settings: &AwsSettings) -> Vec<bool> {
    let choice = |p: &SsoProfile| {
        let chosen = settings.profiles.iter().find(|c| c.name == p.name);
        chosen.map(|c| c.on)
    };
    let mut on = vec![false; profiles.len()];
    let mut seen = HashSet::new();
    for first in profiles {
        if !seen.insert(&first.account_id) {
            continue;
        }
        let of_account = || {
            profiles
                .iter()
                .enumerate()
                .filter(|(_, p)| p.account_id == first.account_id)
        };
        let picked = of_account()
            .find(|(_, p)| choice(p) == Some(true))
            .or_else(|| of_account().next().filter(|(_, p)| choice(p).is_none()));
        if let Some((at, _)) = picked {
            on[at] = true;
        }
    }
    on
}

fn only_on(profiles: &[SsoProfile], settings: &AwsSettings) -> Vec<SsoProfile> {
    let on = switched_on(profiles, settings);
    let pairs = profiles.iter().zip(on);
    pairs
        .filter(|(_, on)| *on)
        .map(|(p, _)| p.clone())
        .collect()
}

fn cost_profiles(profiles: &[SsoProfile], settings: &AwsSettings) -> Vec<SsoProfile> {
    let mut asked = only_on(profiles, settings);
    let named = &settings.cost_profiles;
    asked.retain(|p| named.is_empty() || named.contains(&p.name));
    asked
}

fn regions_in_use(profiles: &[SsoProfile], settings: &AwsSettings) -> Vec<String> {
    let set: Vec<String> = settings
        .regions
        .iter()
        .map(|r| r.trim().to_string())
        .collect();
    let named = || {
        let on = only_on(profiles, settings);
        on.into_iter().filter_map(|p| p.region).collect()
    };
    let mut regions = match set.iter().all(String::is_empty) {
        true => named(),
        false => set,
    };
    let mut seen = HashSet::new();
    regions.retain(|r| !r.is_empty() && seen.insert(r.clone()));
    if regions.is_empty() {
        regions.push("us-east-1".into());
    }
    regions
}

/// The command for an expired login: with the profile that found it out, or, when that one is
/// gone from the file, with one that signs in with the same login.
fn command_for(key: &str, found_by: &str, profiles: &[SsoProfile]) -> String {
    let same = |p: &&SsoProfile| login_key(&p.login) == key;
    let still_there = profiles.iter().filter(same).any(|p| p.name == found_by);
    let other = profiles.iter().find(same).filter(|_| !still_there);
    login_command(other.map_or(found_by, |p| &p.name))
}

/// The entry of `connectors.list`.
fn entry_of(kept: &Kept, profiles: &[SsoProfile], settings: &AwsSettings) -> ConnectorStatus {
    let mut entry = ConnectorStatus {
        name: NAME.into(),
        is_set: kept.connected,
        state: ConnectorState::NotSet,
        ..Default::default()
    };
    if !kept.connected {
        return entry;
    }
    entry.checked_at = kept.checked_at;
    entry.worked_at = kept.worked_at;
    if let Some(why) = &kept.unreachable {
        entry.state = ConnectorState::Unreachable;
        entry.problem = Some(why.clone());
        return entry;
    }
    let asked = only_on(profiles, settings);
    let expired = |p: &SsoProfile| kept.expired.contains_key(&login_key(&p.login));
    if !asked
        .iter()
        .all(|p| expired(p) || kept.barred.contains(&p.name))
    {
        entry.state = match kept.worked_at {
            Some(_) => ConnectorState::Connected,
            None => ConnectorState::Unchecked,
        };
        return entry;
    }
    entry.state = ConnectorState::Refused;
    if let Some(p) = asked.iter().find(|p| expired(p)) {
        let key = login_key(&p.login);
        entry.problem = Some(EXPIRED.into());
        entry.command = Some(command_for(&key, &kept.expired[&key], profiles));
    } else {
        entry.problem = match asked.first() {
            Some(p) => kept.problems.get(&p.name).cloned(),
            None if profiles.is_empty() => Some(NO_PROFILE.into()),
            None => Some(NONE_ON.into()),
        };
    }
    entry
}

/// A sentence for one profile's failure that names no account.
fn denied(action: &str) -> String {
    format!("The permission {action} is missing.")
}

type Answers = Vec<(SsoProfile, Result<String, AwsError>)>;

/// Asks who each profile is, at most four at once and in the file's order. Dropping it starts no
/// further question.
async fn identities(cli: AwsCli, profiles: Vec<SsoProfile>) -> Answers {
    let mut waiting = profiles.into_iter().enumerate();
    let mut running = tokio::task::JoinSet::new();
    let mut answers = Vec::new();
    loop {
        while running.len() < AT_ONCE {
            let Some((at, profile)) = waiting.next() else {
                break;
            };
            let cli = cli.clone();
            running.spawn_blocking(move || {
                let answer = cli.identity(&profile.name);
                (at, profile, answer)
            });
        }
        match running.join_next().await {
            Some(Ok(done)) => answers.push(done),
            Some(Err(e)) => tracing::warn!("a question to AWS was lost: {e}"),
            None => break,
        }
    }
    answers.sort_by_key(|(at, ..)| *at);
    answers.into_iter().map(|(_, p, a)| (p, a)).collect()
}

/// Why none of the profiles that were asked connects.
fn refusal(answers: &Answers) -> RpcError {
    let refused = |reason: String, command: Option<String>| {
        let mut data = json!({"reason": reason});
        if let Some(command) = command {
            data["command"] = command.into();
        }
        RpcError {
            code: error_code::CONNECTOR_REFUSED,
            data: Some(data),
            message: reason,
        }
    };
    let unreachable = |why: &str| rpc(error_code::CONNECTOR_UNREACHABLE, why);
    let found = |wanted: fn(&AwsError) -> bool| {
        let failed = answers
            .iter()
            .filter_map(|(p, a)| Some((p, a.as_ref().err()?)));
        failed.into_iter().find(|(_, e)| wanted(e))
    };
    if found(|e| matches!(e, AwsError::Missing | AwsError::OldCli)).is_some() {
        unreachable(NEEDS_CLI)
    } else if let Some((profile, _)) = found(|e| *e == AwsError::Expired) {
        refused(EXPIRED.into(), Some(login_command(&profile.name)))
    } else if let Some((_, AwsError::Denied(action))) = found(|e| matches!(e, AwsError::Denied(_)))
    {
        refused(denied(action), None)
    } else if let Some((_, AwsError::Other(text))) = found(|e| matches!(e, AwsError::Other(_))) {
        refused(format!("AWS could not be asked: {text}"), None)
    } else {
        unreachable(SILENT)
    }
}

impl Engine {
    /// The owner's SSO profiles, as the file is now. None when it cannot be read.
    fn aws_file(&self) -> Vec<SsoProfile> {
        std::fs::read_to_string(&self.cfg.aws_config_file)
            .map(|text| sso_profiles(&text))
            .unwrap_or_default()
    }

    /// When the next cost question is due, from the times of the last ones. A profile that was
    /// never asked has none, and one whose login is expired is not asked.
    fn aws_next_cost_check(
        &self,
        kept: &Kept,
        settings: &AwsSettings,
        asked: &[SsoProfile],
    ) -> Option<DateTime<Utc>> {
        if !kept.connected || !settings.costs {
            return None;
        }
        asked
            .iter()
            .filter(|p| !kept.expired.contains_key(&login_key(&p.login)))
            .filter_map(|p| self.store.cost_asked_at(&p.name).ok().flatten())
            .map(|at| at + TimeDelta::hours(24))
            .min()
    }

    fn aws_answer(&self, kept: &Kept, settings: &AwsSettings) -> AwsProfiles {
        let profiles = self.aws_file();
        let on = switched_on(&profiles, settings);
        let costs = cost_profiles(&profiles, settings);
        let regions = regions_in_use(&profiles, settings);
        // A login that no profile that is on signs in with is not asked: nothing is said of it.
        let in_use: HashSet<String> = only_on(&profiles, settings)
            .iter()
            .map(|p| login_key(&p.login))
            .collect();
        let listed = profiles.iter().zip(&on).map(|(p, is_on)| {
            let key = login_key(&p.login);
            let command = kept
                .expired
                .get(&key)
                .filter(|_| in_use.contains(&key))
                .map(|found_by| command_for(&key, found_by, &profiles));
            let problem = match command {
                Some(_) => Some(EXPIRED.to_string()),
                None => kept.problems.get(&p.name).filter(|_| *is_on).cloned(),
            };
            let same_as = profiles
                .iter()
                .zip(&on)
                .find(|(other, other_on)| !is_on && **other_on && other.account_id == p.account_id)
                .map(|(other, _)| other.name.clone());
            AwsProfile {
                name: p.name.clone(),
                account_id: p.account_id.clone(),
                region: p.region.clone(),
                on: *is_on,
                same_as,
                problem,
                command,
            }
        });
        let asked_on = on.iter().filter(|on| **on).count();
        AwsProfiles {
            profiles: listed.collect(),
            round_seconds: (12 * asked_on as u64 * regions.len() as u64).max(120),
            regions,
            next_cost_check: self.aws_next_cost_check(kept, settings, &costs),
            cost_per_month_usd: (CENTS_A_MONTH * costs.len()) as f64 / 100.0,
        }
    }

    /// The entry without its times, and the answer of `aws.profiles`: what the apps show.
    fn aws_shown(&self, settings: &Settings) -> (ConnectorStatus, AwsProfiles) {
        let kept = self.connectors.aws.inner.lock().unwrap().kept.clone();
        let mut entry = entry_of(&kept, &self.aws_file(), &settings.aws);
        entry.checked_at = None;
        entry.worked_at = None;
        (entry, self.aws_answer(&kept, &settings.aws))
    }

    /// Changes what is known of AWS, when `of` is still the generation, and tells the apps when
    /// what they show is different now. `before` are the settings that they last saw.
    fn aws_change_from<T>(
        &self,
        before: &Settings,
        of: Option<u64>,
        change: impl FnOnce(&mut Kept) -> T,
    ) -> Option<T> {
        let state = &self.connectors.aws;
        let mut told = state.told.lock().unwrap();
        if told.is_none() {
            *told = Some(self.aws_shown(before));
        }
        let done = {
            let mut inner = state.inner.lock().unwrap();
            if of.is_some_and(|g| g != inner.generation) {
                return None;
            }
            let was = inner.kept.clone();
            let done = change(&mut inner.kept);
            if inner.kept != was {
                state.save(&inner.kept);
            }
            done
        };
        let shown = self.aws_shown(&self.settings());
        if told.as_ref() != Some(&shown) {
            *told = Some(shown);
            self.bus.publish(&Event::ConnectorsChanged {});
        }
        Some(done)
    }

    fn aws_change<T>(&self, change: impl FnOnce(&mut Kept) -> T) -> T {
        self.aws_change_from(&self.settings(), None, change)
            .expect("no generation to miss")
    }

    fn aws_notice(&self) {
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::ConnectorRefused,
            title: "AWS is not connected any more".into(),
            body: EXPIRED.into(),
            session_id: None,
            connector: Some(NAME.into()),
            question_id: None,
        });
    }

    fn aws_connected(&self) -> bool {
        self.connectors.aws.inner.lock().unwrap().kept.connected
    }

    /// `aws` is in `enabled_sources` exactly when it is connected and alarms or costs are on.
    pub(in crate::engine) fn aws_keep_source(&self, settings: &mut Settings) {
        let on = self.aws_connected() && (settings.aws.alarms || settings.aws.costs);
        let sources = &mut settings.enabled_sources;
        if !on {
            sources.retain(|k| *k != SourceKind::Aws);
        } else if !sources.contains(&SourceKind::Aws) {
            sources.push(SourceKind::Aws);
        }
    }

    /// Settings were saved: the profiles may be others now, and so may what is listed.
    pub(in crate::engine) fn aws_settings_changed(&self, before: &Settings, after: &Settings) {
        self.aws_change_from(before, None, |_| ());
        let shown = |s: &Settings| s.enabled_sources.contains(&SourceKind::Aws);
        if shown(before) != shown(after) || before.aws != after.aws {
            self.publish_unseen();
        }
    }

    pub(in crate::engine) fn aws_entry(&self) -> ConnectorStatus {
        let kept = self.connectors.aws.inner.lock().unwrap().kept.clone();
        entry_of(&kept, &self.aws_file(), &self.settings().aws)
    }

    pub(in crate::engine) fn aws_profiles(&self) -> AwsProfiles {
        // Also what the apps are compared with from now on.
        self.aws_change(|_| ());
        let kept = self.connectors.aws.inner.lock().unwrap().kept.clone();
        self.aws_answer(&kept, &self.settings().aws)
    }

    /// Takes over what the profiles answered. Gives how many logins expired just now.
    fn aws_answered(kept: &mut Kept, answers: &Answers, now: DateTime<Utc>) -> usize {
        let mut works = HashSet::new();
        let mut expired: BTreeMap<String, &str> = BTreeMap::new();
        let (mut heard, mut missing) = (false, false);
        for (profile, answer) in answers {
            let name = &profile.name;
            let key = login_key(&profile.login);
            match answer {
                Ok(_) => {
                    works.insert(key);
                    // Only what this question had found: the rounds know their own.
                    if kept.barred.remove(name) {
                        kept.problems.remove(name);
                    }
                }
                Err(AwsError::Expired) => {
                    expired.entry(key).or_insert(name);
                }
                Err(AwsError::Denied(action)) => {
                    kept.barred.insert(name.clone());
                    kept.problems.insert(name.clone(), denied(action));
                }
                Err(AwsError::Other(text)) => {
                    let problem = format!("AWS could not be asked: {text}");
                    kept.problems.insert(name.clone(), problem);
                }
                Err(AwsError::Missing | AwsError::OldCli) => missing = true,
                Err(AwsError::Throttled | AwsError::NoAnswer) => {}
            }
            heard |= matches!(
                answer,
                Ok(_) | Err(AwsError::Expired | AwsError::Denied(_) | AwsError::Other(_))
            );
        }
        if answers.is_empty() {
            return 0;
        }
        kept.checked_at = Some(now);
        kept.unreachable = match (missing, heard) {
            (true, _) => Some(NEEDS_CLI.into()),
            (false, false) => Some(SILENT.into()),
            (false, true) => None,
        };
        if !works.is_empty() {
            kept.worked_at = Some(now);
        }
        for key in &works {
            kept.expired.remove(key);
        }
        let mut new = 0;
        for (key, found_by) in expired {
            if !works.contains(&key) && !kept.expired.contains_key(&key) {
                kept.expired.insert(key, found_by.to_string());
                new += 1;
            }
        }
        new
    }

    /// Asks each profile that is on who it is, and connects when at least one answers.
    pub(in crate::engine) async fn aws_connect(&self, conn: &Conn) -> ApiResult {
        let profiles = self.aws_file();
        let refused = |why: &str| RpcError {
            code: error_code::CONNECTOR_REFUSED,
            data: Some(json!({"reason": why})),
            message: why.into(),
        };
        if profiles.is_empty() {
            return Err(refused(NO_PROFILE));
        }
        let asked = only_on(&profiles, &self.settings().aws);
        if asked.is_empty() {
            return Err(refused(NONE_ON));
        }
        let generation = self.connectors.aws.inner.lock().unwrap().generation;
        let answers = tokio::select! {
            answers = identities(self.aws_cli(), asked) => answers,
            () = caller::gone() => return Err(cancelled()),
        };
        if !answers.iter().any(|(_, a)| a.is_ok()) {
            return Err(refusal(&answers));
        }
        let _change = self.connectors.change.lock().await;
        let disconnected = self.connectors.aws.inner.lock().unwrap().generation != generation;
        if conn.is_gone() || disconnected {
            return Err(cancelled());
        }
        // What the apps know now, before it changes.
        self.aws_change(|_| ());
        // Connected and on in one step, so that a `settings.save` meanwhile keeps it.
        let mut was = false;
        let saved = self.change_settings(|settings| {
            let mut inner = self.connectors.aws.inner.lock().unwrap();
            was = std::mem::replace(&mut inner.kept.connected, true);
            drop(inner);
            self.aws_keep_source(settings);
        });
        if let Err(e) = saved {
            self.connectors.aws.inner.lock().unwrap().kept.connected = was;
            return Err(e);
        }
        let now = self.now();
        let new = self.aws_change(|kept| Self::aws_answered(kept, &answers, now));
        for _ in 0..new {
            self.aws_notice();
        }
        self.publish_unseen();
        to_value(&self.aws_entry())
    }

    /// Asks the profiles again. Without a connection nothing is asked.
    pub(in crate::engine) async fn aws_check(&self) -> ApiResult {
        let (connected, generation) = {
            let inner = self.connectors.aws.inner.lock().unwrap();
            (inner.kept.connected, inner.generation)
        };
        if connected {
            let asked = only_on(&self.aws_file(), &self.settings().aws);
            let answers = identities(self.aws_cli(), asked).await;
            let now = self.now();
            let new = self.aws_change_from(&self.settings(), Some(generation), |kept| {
                Self::aws_answered(kept, &answers, now)
            });
            for _ in 0..new.unwrap_or(0) {
                self.aws_notice();
            }
        }
        to_value(&self.aws_entry())
    }

    /// Turns the source off and forgets what was known. Nothing of the owner's is deleted.
    pub(in crate::engine) async fn aws_disconnect(&self) -> ApiResult {
        let _change = self.connectors.change.lock().await;
        self.aws_change(|_| ());
        // Off in one step with the settings, as when it was connected.
        let mut was = false;
        let saved = self.change_settings(|settings| {
            let mut inner = self.connectors.aws.inner.lock().unwrap();
            was = std::mem::replace(&mut inner.kept.connected, false);
            drop(inner);
            self.aws_keep_source(settings);
        });
        if let Err(e) = saved {
            self.connectors.aws.inner.lock().unwrap().kept.connected = was;
            return Err(e);
        }
        self.connectors.aws.inner.lock().unwrap().generation += 1;
        self.aws_change(|kept| {
            *kept = Kept::default();
            self.connectors.aws.save(kept);
        });
        self.publish_unseen();
        to_value(&self.aws_entry())
    }
}

/// What connecting gives the rounds.
#[allow(dead_code)] // Task 5 calls these and removes this.
impl Engine {
    /// The profiles that are on, read from the owner's file as it is now.
    pub(in crate::engine) fn aws_asked(&self) -> Vec<SsoProfile> {
        // The rounds are who finds the file changed.
        self.aws_change(|_| ());
        only_on(&self.aws_file(), &self.settings().aws)
    }

    /// The profiles to ask about costs: of those that are on, the ones named in
    /// `cost_profiles`, or all of them when it is empty.
    pub(in crate::engine) fn aws_cost_asked(&self) -> Vec<SsoProfile> {
        self.aws_change(|_| ());
        cost_profiles(&self.aws_file(), &self.settings().aws)
    }

    /// The regions to look for alarms in: the setting, else those of the profiles that are
    /// on, else `us-east-1`.
    pub(in crate::engine) fn aws_regions(&self) -> Vec<String> {
        regions_in_use(&self.aws_file(), &self.settings().aws)
    }

    /// `profile` found `login` expired: the state, the sentence and the command of every
    /// profile of the login, and one notice for it, not one for each profile or round.
    pub(in crate::engine) fn aws_login_expired(&self, login: &SsoLogin, profile: &str) {
        let now = self.now();
        let new = self.aws_change(|kept| {
            if !kept.connected {
                return false;
            }
            kept.checked_at = Some(now);
            kept.unreachable = None;
            let key = login_key(login);
            let new = !kept.expired.contains_key(&key);
            if new {
                kept.expired.insert(key, profile.to_string());
            }
            new
        });
        if new {
            self.aws_notice();
        }
    }

    /// `login` answered: what was said of its expiry goes, and the next one is told again.
    pub(in crate::engine) fn aws_login_works(&self, login: &SsoLogin) {
        let now = self.now();
        self.aws_change(|kept| {
            if !kept.connected {
                return;
            }
            kept.expired.remove(&login_key(login));
            kept.unreachable = None;
            kept.checked_at = Some(now);
            kept.worked_at = Some(now);
        });
    }

    /// What is wrong with this one profile, such as a permission it lacks; `None` when
    /// nothing is any more.
    pub(in crate::engine) fn aws_profile_problem(&self, profile: &str, problem: Option<String>) {
        self.aws_change(|kept| {
            if !kept.connected {
                return;
            }
            match problem {
                Some(problem) => {
                    kept.problems.insert(profile.to_string(), problem);
                }
                None => {
                    kept.problems.remove(profile);
                    kept.barred.remove(profile);
                }
            }
        });
    }

    /// AWS could not be asked at all; `why` is the sentence of the entry.
    pub(in crate::engine) fn aws_unreachable(&self, why: &str) {
        let now = self.now();
        self.aws_change(|kept| {
            if !kept.connected {
                return;
            }
            kept.unreachable = Some(why.to_string());
            kept.checked_at = Some(now);
        });
    }

    /// The `aws` command, run by the broker's command runner: a test puts a stand-in there.
    pub(in crate::engine) fn aws_cli(&self) -> AwsCli {
        self.broker.aws_cli()
    }
}
