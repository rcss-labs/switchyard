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
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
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
const UNREADABLE: &str =
    "Switchyard cannot read what it kept of AWS. Disconnect AWS and connect it again.";
const AT_ONCE: usize = 4;
/// Begins the problem of a profile whose identity question failed for a reason that can pass.
const COULD_NOT_ASK: &str = "AWS could not be asked: ";
/// Rounds in a row without an answer before the entry says so, as for the other sources.
const SILENT_ROUNDS: u32 = 3;
/// $0.01 for one question a day, in cents a month.
const CENTS_A_MONTH: usize = 30;

/// What is stored of AWS, so that it is there right after a start; no secret.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    connected: bool,
    /// The expired logins, each with the profile that found it out, for the command.
    expired: BTreeMap<String, String>,
    /// Why a profile could not say who it is: it does not work.
    identity: BTreeMap<String, String>,
    /// What the alarm rounds found wrong with a profile, such as a permission it lacks.
    problems: BTreeMap<String, String>,
    /// The same of the cost checks, which no alarm round takes away.
    cost_problems: BTreeMap<String, String>,
    unreachable: Option<String>,
    checked_at: Option<DateTime<Utc>>,
    worked_at: Option<DateTime<Utc>>,
    /// The file is there and says nothing: it is left alone until the owner connects again or
    /// disconnects.
    #[serde(skip)]
    unreadable: bool,
}

#[derive(Default, Clone)]
struct Inner {
    kept: Kept,
    /// Counts the disconnects, so that an answer asked before one is dropped.
    generation: u64,
    /// Numbers the questions, so that a late answer does not overwrite a newer one.
    questions: u64,
    /// The number of the newest answer taken of each login.
    heard: HashMap<String, u64>,
    /// Rounds in a row in which nobody answered.
    silent: u32,
}

impl Inner {
    fn question(&mut self) -> u64 {
        self.questions += 1;
        self.questions
    }

    /// AWS answered now: what was asked before says nothing new of this login.
    fn answered(&mut self, login: Option<String>, now: DateTime<Utc>) {
        let number = self.question();
        if let Some(login) = login {
            self.heard.insert(login, number);
        }
        self.silent = 0;
        self.kept.unreachable = None;
        self.kept.checked_at = Some(now);
    }
}

pub(in crate::engine) struct AwsState {
    file: PathBuf,
    inner: Mutex<Inner>,
    /// The entry, without its times, and the answer of `aws.profiles` that the apps last heard
    /// of.
    told: Mutex<Option<(ConnectorStatus, AwsProfiles)>>,
    /// Counts the saved settings, so that a long question reads them again only then.
    saved: AtomicU64,
}

impl AwsState {
    pub(in crate::engine) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("aws.json");
        let read = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Kept::default()),
            Err(e) => Err(e.to_string()),
        };
        let kept = read.unwrap_or_else(|e| {
            tracing::warn!("cannot read what was kept of AWS: {e}");
            Kept {
                unreadable: true,
                ..Kept::default()
            }
        });
        Self {
            file,
            inner: Mutex::new(Inner {
                kept,
                ..Inner::default()
            }),
            told: Mutex::new(None),
            saved: AtomicU64::new(0),
        }
    }

    fn write(&self, kept: &Kept) -> std::io::Result<()> {
        let text = serde_json::to_vec(kept).map_err(std::io::Error::other)?;
        self.replace(&text)
    }

    /// Written beside the file and renamed over it, so that a full disk leaves it as it was.
    fn replace(&self, text: &[u8]) -> std::io::Result<()> {
        let new = self.file.with_extension("json.new");
        std::fs::write(&new, text)?;
        std::fs::rename(&new, &self.file)
    }

    /// Puts the file back to what was read of it before; `None` when there was none.
    fn restore(&self, was: Option<Vec<u8>>) {
        let restored = match was {
            Some(text) => self.replace(&text),
            None => std::fs::remove_file(&self.file),
        };
        if let Err(e) = restored {
            tracing::warn!("cannot put back what was known of AWS: {e}");
        }
    }
}

/// `aws` is in `enabled_sources` exactly when it is connected and alarms or costs are on.
fn keep_source(settings: &mut Settings, connected: bool) {
    let on = connected && (settings.aws.alarms || settings.aws.costs);
    let sources = &mut settings.enabled_sources;
    if !on {
        sources.retain(|k| *k != SourceKind::Aws);
    } else if !sources.contains(&SourceKind::Aws) {
        sources.push(SourceKind::Aws);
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
    if kept.unreadable {
        entry.is_set = true;
        entry.state = ConnectorState::Unreachable;
        entry.problem = Some(UNREADABLE.into());
        return entry;
    }
    if !kept.connected {
        return entry;
    }
    entry.checked_at = kept.checked_at;
    entry.worked_at = kept.worked_at;
    let asked = only_on(profiles, settings);
    let expired = |p: &SsoProfile| kept.expired.contains_key(&login_key(&p.login));
    let works = |p: &SsoProfile| !expired(p) && !kept.identity.contains_key(&p.name);
    // Silence does not hide that no login works.
    if asked.iter().any(works) {
        match &kept.unreachable {
            Some(why) => {
                entry.state = ConnectorState::Unreachable;
                entry.problem = Some(why.clone());
            }
            None => {
                entry.state = match kept.worked_at {
                    Some(_) => ConnectorState::Connected,
                    None => ConnectorState::Unchecked,
                }
            }
        }
        return entry;
    }
    entry.state = ConnectorState::Refused;
    if let Some(p) = asked.iter().find(|p| expired(p)) {
        let key = login_key(&p.login);
        entry.problem = Some(EXPIRED.into());
        entry.command = Some(command_for(&key, &kept.expired[&key], profiles));
    } else {
        entry.problem = match asked.first() {
            Some(p) => kept.identity.get(&p.name).cloned(),
            None if profiles.is_empty() => Some(NO_PROFILE.into()),
            None => Some(NONE_ON.into()),
        };
    }
    entry
}

/// A sentence for one profile's failure that names no account.
pub(super) fn denied(action: &str) -> String {
    format!("The permission {action} is missing.")
}

/// The profile asked, the number of the question and its answer.
type Answer = (SsoProfile, u64, Result<String, AwsError>);
type Answers = Vec<Answer>;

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
            .filter_map(|(p, _, a)| Some((p, a.as_ref().err()?)));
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

    /// When the next cost question is due, from the times of the last ones: a profile that was
    /// never asked is due at `now`. One whose login is expired is not asked.
    fn aws_next_cost_check(
        &self,
        kept: &Kept,
        settings: &AwsSettings,
        asked: &[SsoProfile],
        now: DateTime<Utc>,
    ) -> Option<DateTime<Utc>> {
        if !kept.connected || !settings.costs {
            return None;
        }
        asked
            .iter()
            .filter(|p| !kept.expired.contains_key(&login_key(&p.login)))
            .filter_map(|p| match self.aws_cost_asked_at(p) {
                Ok(Some(at)) => Some(at + TimeDelta::hours(24)),
                Ok(None) => Some(now),
                Err(_) => None,
            })
            .min()
    }

    fn aws_answer(&self, kept: &Kept, settings: &AwsSettings, now: DateTime<Utc>) -> AwsProfiles {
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
                None => kept
                    .identity
                    .get(&p.name)
                    .or_else(|| kept.problems.get(&p.name))
                    .or_else(|| kept.cost_problems.get(&p.name).filter(|_| settings.costs))
                    .filter(|_| *is_on)
                    .cloned(),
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
            next_cost_check: self.aws_next_cost_check(kept, settings, &costs, now),
            cost_per_month_usd: (CENTS_A_MONTH * costs.len()) as f64 / 100.0,
        }
    }

    /// The entry without its times, and the answer of `aws.profiles`: what the apps show.
    fn aws_shown(&self, settings: &Settings) -> (ConnectorStatus, AwsProfiles) {
        let kept = self.connectors.aws.inner.lock().unwrap().kept.clone();
        let mut entry = entry_of(&kept, &self.aws_file(), &settings.aws);
        entry.checked_at = None;
        entry.worked_at = None;
        // "Due now" stays the same answer however late it is read.
        let due = DateTime::UNIX_EPOCH;
        (entry, self.aws_answer(&kept, &settings.aws, due))
    }

    /// Changes what is known of AWS, when `of` is still the generation, and tells the apps when
    /// what they show is different now. `before` are the settings that they last saw.
    fn aws_change_from<T>(
        &self,
        before: &Settings,
        of: Option<u64>,
        change: impl FnOnce(&mut Inner) -> T,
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
            let done = change(&mut inner);
            if inner.kept != was && !inner.kept.unreadable {
                if let Err(e) = state.write(&inner.kept) {
                    tracing::warn!("cannot remember what is known of AWS: {e}");
                }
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

    fn aws_change<T>(&self, change: impl FnOnce(&mut Inner) -> T) -> T {
        self.aws_change_from(&self.settings(), None, change)
            .expect("no generation to miss")
    }

    /// Connects or disconnects: what is kept of AWS and the settings are saved together, or
    /// neither is.
    fn aws_switch<T>(&self, change: impl FnOnce(&mut Inner) -> T) -> Result<T, RpcError> {
        let state = &self.connectors.aws;
        let _settings = self.settings_lock.lock().unwrap();
        let mut inner = state.inner.lock().unwrap();
        let mut next = inner.clone();
        let done = change(&mut next);
        let cannot = |e| internal(format!("Switchyard cannot save the AWS connection: {e}"));
        // What cannot be read cannot be put back; a file that never could be is replaced.
        let lost = inner.kept.unreadable;
        let was = match std::fs::read(&state.file) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound || lost => None,
            Err(e) => return Err(cannot(e)),
        };
        state.write(&next.kept).map_err(cannot)?;
        let mut settings = self.settings();
        keep_source(&mut settings, next.kept.connected);
        if let Err(e) = self.store.put_settings(&settings) {
            if !lost || was.is_some() {
                state.restore(was);
            }
            return Err(store_err(e));
        }
        *inner = next;
        Ok(done)
    }

    /// The login of `profile` expired just now.
    fn aws_notice(&self, profile: &str) {
        // Refused: no login works any more.
        let (title, body) = match self.aws_entry().state {
            ConnectorState::Refused => ("AWS is not connected any more", EXPIRED.to_string()),
            _ => (
                "An AWS login has expired",
                format!("The SSO login of the profile {profile} is expired."),
            ),
        };
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::ConnectorRefused,
            title: title.into(),
            body,
            session_id: None,
            connector: Some(NAME.into()),
            question_id: None,
        });
    }

    pub(super) fn aws_connected(&self) -> bool {
        self.connectors.aws.inner.lock().unwrap().kept.connected
    }

    /// Keeps `aws` in the settings that are about to be saved as it is connected.
    pub(in crate::engine) fn aws_keep_source(&self, settings: &mut Settings) {
        keep_source(settings, self.aws_connected());
    }

    /// At a start the two files can disagree: what is kept of AWS decides.
    pub(in crate::engine) fn aws_keep_source_at_start(&self) -> Result<(), StoreError> {
        let _guard = self.settings_lock.lock().unwrap();
        // Settings that cannot be read are not replaced.
        let Ok(Some(mut settings)) = self.store.get_settings() else {
            return Ok(());
        };
        let was = settings.enabled_sources.clone();
        keep_source(&mut settings, self.aws_connected());
        if settings.enabled_sources != was {
            self.store.put_settings(&settings)?;
        }
        Ok(())
    }

    /// Settings were saved: the profiles may be others now, and so may what is listed.
    pub(in crate::engine) fn aws_settings_changed(&self, before: &Settings, after: &Settings) {
        self.connectors.aws.saved.fetch_add(1, Ordering::SeqCst);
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
        self.aws_answer(&kept, &self.settings().aws, self.now())
    }

    fn aws_names_on(&self) -> HashSet<String> {
        let on = only_on(&self.aws_file(), &self.settings().aws);
        on.into_iter().map(|p| p.name).collect()
    }

    /// Asks who each profile is, at most four at once and in the file's order, leaving out one
    /// that was switched off meanwhile. When the first four are all silent, no more are asked.
    /// Dropping it starts no further question.
    async fn aws_identities(&self, profiles: Vec<SsoProfile>) -> Answers {
        let cli = self.aws_cli();
        let mut waiting = profiles.into_iter().enumerate();
        let mut running = tokio::task::JoinSet::new();
        let mut answers: Vec<(usize, Answer)> = Vec::new();
        // The profiles that are on, as of so many saved settings.
        let mut on: Option<(u64, HashSet<String>)> = None;
        loop {
            let silent = answers.iter().all(|(_, (_, _, answer))| {
                matches!(answer, Err(AwsError::NoAnswer | AwsError::Throttled))
            });
            while running.len() < AT_ONCE && !(silent && answers.len() + running.len() >= AT_ONCE) {
                let Some((at, profile)) = waiting.next() else {
                    break;
                };
                let saved = self.connectors.aws.saved.load(Ordering::SeqCst);
                if on.as_ref().is_none_or(|(of, _)| *of != saved) {
                    on = Some((saved, self.aws_names_on()));
                }
                if !on
                    .as_ref()
                    .is_some_and(|(_, on)| on.contains(&profile.name))
                {
                    continue;
                }
                let number = self.connectors.aws.inner.lock().unwrap().question();
                let cli = cli.clone();
                running.spawn_blocking(move || {
                    let answer = cli.identity(&profile.name);
                    (at, (profile, number, answer))
                });
            }
            match running.join_next().await {
                Some(Ok(done)) => answers.push(done),
                Some(Err(e)) => tracing::warn!("a question to AWS was lost: {e}"),
                None => break,
            }
        }
        answers.sort_by_key(|(at, _)| *at);
        answers.into_iter().map(|(_, answer)| answer).collect()
    }

    /// Takes over what the profiles answered, but for a login that answered a later question
    /// already. Gives, for each login that expired just now, the profile that found it out.
    fn aws_answered(inner: &mut Inner, answers: &Answers, now: DateTime<Utc>) -> Vec<String> {
        let newest = inner.heard.clone();
        let fresh = answers.iter().filter(|(p, number, _)| {
            let taken = newest.get(&login_key(&p.login));
            taken.is_none_or(|taken| number > taken)
        });
        let kept = &mut inner.kept;
        let mut works = HashSet::new();
        let mut expired: BTreeMap<String, &str> = BTreeMap::new();
        let (mut any, mut heard, mut missing) = (false, false, false);
        for (profile, number, answer) in fresh {
            let name = &profile.name;
            let key = login_key(&profile.login);
            let last = inner.heard.entry(key.clone()).or_default();
            *last = (*last).max(*number);
            any = true;
            heard |= matches!(
                answer,
                Ok(_) | Err(AwsError::Expired | AwsError::Denied(_) | AwsError::Other(_))
            );
            match answer {
                Ok(_) => {
                    works.insert(key);
                    kept.identity.remove(name);
                }
                Err(AwsError::Expired) => {
                    kept.identity.remove(name);
                    expired.entry(key).or_insert(name);
                }
                Err(AwsError::Denied(action)) => {
                    kept.identity.insert(name.clone(), denied(action));
                }
                Err(AwsError::Other(text)) => {
                    let problem = format!("{COULD_NOT_ASK}{text}");
                    kept.identity.insert(name.clone(), problem);
                }
                Err(AwsError::Missing | AwsError::OldCli) => missing = true,
                Err(AwsError::Throttled | AwsError::NoAnswer) => {}
            }
        }
        if !any {
            return Vec::new();
        }
        if heard {
            inner.silent = 0;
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
        let mut new = Vec::new();
        for (key, found_by) in expired {
            if !works.contains(&key) && !kept.expired.contains_key(&key) {
                kept.expired.insert(key, found_by.to_string());
                new.push(found_by.to_string());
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
            answers = self.aws_identities(asked) => answers,
            () = caller::gone() => return Err(cancelled()),
        };
        if !answers.iter().any(|(_, _, a)| a.is_ok()) {
            return Err(refusal(&answers));
        }
        let _change = self.connectors.change.lock().await;
        let disconnected = self.connectors.aws.inner.lock().unwrap().generation != generation;
        if conn.is_gone() || disconnected {
            return Err(cancelled());
        }
        // What the apps know now, before it changes.
        self.aws_change(|_| ());
        let now = self.now();
        let new = self.aws_switch(|inner| {
            inner.kept.connected = true;
            inner.kept.unreadable = false;
            Self::aws_answered(inner, &answers, now)
        })?;
        self.aws_change(|_| ());
        for profile in new {
            self.aws_notice(&profile);
        }
        self.publish_unseen();
        self.aws_wake();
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
            let answers = self.aws_identities(asked).await;
            let now = self.now();
            let new = self.aws_change_from(&self.settings(), Some(generation), |inner| {
                Self::aws_answered(inner, &answers, now)
            });
            for profile in new.into_iter().flatten() {
                self.aws_notice(&profile);
            }
        }
        to_value(&self.aws_entry())
    }

    /// Turns the source off and forgets what was known. Nothing of the owner's is deleted.
    pub(in crate::engine) async fn aws_disconnect(&self) -> ApiResult {
        let _change = self.connectors.change.lock().await;
        self.aws_change(|_| ());
        self.aws_switch(|inner| {
            // Before it is off, so that nothing asked until now is taken.
            inner.generation += 1;
            inner.silent = 0;
            inner.kept = Kept::default();
        })?;
        self.aws_change(|_| ());
        self.publish_unseen();
        to_value(&self.aws_entry())
    }
}

/// What connecting gives the rounds.
impl Engine {
    /// The profiles that are on, those asked about costs, and the regions: a look at the file,
    /// which tells the apps nothing.
    pub(in crate::engine) fn aws_places(
        &self,
        settings: &AwsSettings,
    ) -> (Vec<SsoProfile>, Vec<SsoProfile>, Vec<String>) {
        let file = self.aws_file();
        (
            only_on(&file, settings),
            cost_profiles(&file, settings),
            regions_in_use(&file, settings),
        )
    }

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
    /// profile of the login, and one notice for it, not one for each profile or round. AWS did
    /// answer, so `unreachable` ends and the silent rounds are counted from the start again.
    pub(in crate::engine) fn aws_login_expired(&self, login: &SsoLogin, profile: &str) {
        let now = self.now();
        let new = self.aws_change(|inner| {
            if !inner.kept.connected {
                return false;
            }
            let key = login_key(login);
            inner.answered(Some(key.clone()), now);
            let new = !inner.kept.expired.contains_key(&key);
            if new {
                inner.kept.expired.insert(key, profile.to_string());
            }
            new
        });
        if new {
            self.aws_notice(profile);
        }
    }

    /// AWS answered with `login`, whatever the answer was except a refusal of the login:
    /// `unreachable` ends, what was said of its expiry goes, and the next one is told again.
    pub(in crate::engine) fn aws_login_works(&self, login: &SsoLogin) {
        let now = self.now();
        self.aws_change(|inner| {
            if !inner.kept.connected {
                return;
            }
            let key = login_key(login);
            inner.answered(Some(key.clone()), now);
            inner.kept.expired.remove(&key);
            inner.kept.worked_at = Some(now);
        });
    }

    /// AWS answered for this one profile, so `unreachable` ends. `Some` is what a round found
    /// wrong, such as a permission it lacks, in place of what an earlier round found, and it ends
    /// a passing failure of the identity question. `None`:
    /// nothing is, and a refusal of the profile's identity is lifted too. A round's problem
    /// does not replace a refusal of the identity, which is shown first.
    pub(in crate::engine) fn aws_profile_problem(&self, profile: &str, problem: Option<String>) {
        self.aws_problem(profile, problem, |kept| &mut kept.problems);
    }

    /// The same for what a cost check found, which is kept apart from the alarm rounds'.
    pub(in crate::engine) fn aws_cost_problem(&self, profile: &str, problem: Option<String>) {
        self.aws_problem(profile, problem, |kept| &mut kept.cost_problems);
    }

    fn aws_problem(
        &self,
        profile: &str,
        problem: Option<String>,
        of: fn(&mut Kept) -> &mut BTreeMap<String, String>,
    ) {
        let now = self.now();
        let file = self.aws_file();
        let login = file.iter().find(|p| p.name == profile);
        let login = login.map(|p| login_key(&p.login));
        self.aws_change(|inner| {
            if !inner.kept.connected {
                return;
            }
            inner.answered(login, now);
            match problem {
                Some(problem) => {
                    // AWS answered: what kept the profile from saying who it is has passed.
                    let identity = inner.kept.identity.get(profile);
                    if identity.is_some_and(|why| why.starts_with(COULD_NOT_ASK)) {
                        inner.kept.identity.remove(profile);
                    }
                    of(&mut inner.kept).insert(profile.to_string(), problem);
                }
                None => {
                    of(&mut inner.kept).remove(profile);
                    inner.kept.identity.remove(profile);
                }
            }
        });
    }

    /// To be called once for a round in which nobody answered; `why` is the sentence of the
    /// entry. It is `unreachable` at the third call in a row: `aws_login_works`,
    /// `aws_login_expired` and `aws_profile_problem` start the count again. A state `refused`
    /// is not hidden by it.
    pub(in crate::engine) fn aws_unreachable(&self, why: &str) {
        let now = self.now();
        self.aws_change(|inner| {
            if !inner.kept.connected {
                return;
            }
            inner.silent = inner.silent.saturating_add(1);
            inner.kept.checked_at = Some(now);
            if inner.silent >= SILENT_ROUNDS {
                inner.kept.unreachable = Some(why.to_string());
            }
        });
    }

    /// The `aws` command, run by the broker's command runner: a test puts a stand-in there.
    pub(in crate::engine) fn aws_cli(&self) -> AwsCli {
        self.broker.aws_cli()
    }
}

#[cfg(test)]
mod tests;
