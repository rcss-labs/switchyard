//! AWS alarms and unusual costs: the words of the card and of the login rows, and what is saved.
//! docs/api.md "AWS", docs/superpowers/specs/2026-12-25-aws-inbox-design.md.

use chrono::{DateTime, TimeZone};
use serde_json::{json, Value};
use std::fmt;
use switchyard_proto::{AwsProfile, AwsSettings, ConnectorStatus};

pub const PROFILES: &str = "Profiles";
pub const REGIONS: &str = "Regions";
pub const ALARMS: &str = "Alarms in the Inbox";
pub const COSTS: &str = "Unusual costs in the Inbox";
pub const TAG: &str = "Tag";
pub const VALUE: &str = "Value";
pub const ANY: &str = "(any)";
pub const CHECK_WITH: &str = "Check with";
pub const FROM: &str = "From";
pub const NO_TAG: &str = "Set a tag to see alarms.";
pub const NO_PROFILE: &str = "No SSO profile found. Run `aws configure sso`.";
pub const ONLY_SSO: &str =
    "Switchyard only uses your SSO profiles. An agent can do whatever the profile it uses can do.";
pub const AMOUNT_PROBLEM: &str = "Enter an amount in US dollars, 0 or more.";
pub const MANAGEMENT: &str =
    "If you have a management account with cost monitors, choose only that one.";
pub const NO_MONITOR: &str = "An account without a cost monitor finds nothing.";
pub const NONE_ON: &str = "None of these profiles is on, so costs are not checked.";
pub const REGIONS_HINT: &str = "Where alarms are looked for. Separate them with commas. Empty: the regions your profiles name.";
pub const FROM_PROFILES: &str = "From your profiles";
pub const REGION_NAMES: &str = "Region names";
pub const CHECKING: &str = "Checking your profiles\u{2026}";
pub const MONITOR_PAGE: &str =
    "https://docs.aws.amazon.com/cost-management/latest/userguide/getting-started-ad.html";
pub const MONITOR_TITLE: &str = "Set up a cost monitor";
pub const COPY_COMMAND: &str = "Copy command";

/// One change of the owner to `Settings.aws`.
#[derive(Debug, Clone, PartialEq)]
pub enum AwsChange {
    Profile { name: String, on: bool },
    Regions(Vec<String>),
    Alarms(bool),
    TagKey(String),
    TagValue(String),
    Costs(bool),
    CostProfiles(Vec<String>),
    CostMin(f64),
}

/// The whole `aws` object to save: what is stored, with the change on top. What this app does not
/// know, and what was not changed, stays.
pub fn apply(stored: Option<&Value>, change: &AwsChange) -> Value {
    let mut aws = json!(AwsSettings::default());
    if let (Some(all), Some(stored)) = (aws.as_object_mut(), stored.and_then(Value::as_object)) {
        all.extend(stored.clone());
    }
    let (key, value) = match change {
        AwsChange::Profile { name, on } => {
            choose(&mut aws, name, *on);
            return aws;
        }
        AwsChange::Regions(regions) => ("regions", json!(regions)),
        AwsChange::Alarms(on) => ("alarms", json!(on)),
        AwsChange::TagKey(key) => ("tag_key", json!(key)),
        AwsChange::TagValue(value) => ("tag_value", json!(value)),
        AwsChange::Costs(on) => ("costs", json!(on)),
        AwsChange::CostProfiles(names) => ("cost_profiles", json!(names)),
        AwsChange::CostMin(amount) => ("cost_min_usd", json!(amount)),
    };
    aws[key] = value;
    aws
}

fn choose(aws: &mut Value, name: &str, on: bool) {
    if !aws["profiles"].is_array() {
        aws["profiles"] = json!([]);
    }
    let Some(choices) = aws["profiles"].as_array_mut() else {
        return;
    };
    match choices.iter_mut().find(|c| c["name"] == name) {
        Some(choice) => choice["on"] = json!(on),
        None => choices.push(json!({"name": name, "on": on})),
    }
}

/// What the owner changed on the card and has not saved. Everything else shows what Core says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AwsDraft {
    /// In the order the owner made them.
    pub profiles: Vec<(String, bool)>,
    /// As typed, like the amount.
    pub regions: Option<String>,
    pub alarms: Option<bool>,
    pub tag_key: Option<String>,
    pub tag_value: Option<String>,
    pub costs: Option<bool>,
    pub cost_profiles: Option<Vec<String>>,
    pub amount: Option<String>,
    /// Switches that were saved, until Core has answered about the profiles since.
    pub kept: Vec<(String, bool)>,
    /// Saves that have not been answered. Until they are, nothing is compared with what is
    /// stored, which is about to be what was sent.
    pub sending: u32,
}

impl AwsDraft {
    /// Core has answered about the profiles since the last save: its answer counts.
    pub fn answered(&mut self) {
        self.kept.clear();
    }

    /// A save begins: what it sends.
    pub fn send(&mut self) -> AwsDraft {
        self.sending += 1;
        self.clone()
    }

    /// The save did not work.
    pub fn failed(&mut self, profiles: &[AwsProfile]) {
        self.sending = self.sending.saturating_sub(1);
        if self.sending == 0 {
            // A switch that was put back meanwhile is no change of what is still stored.
            let stored: Vec<(String, bool)> = profiles
                .iter()
                .map(|p| (p.name.clone(), self.stored_on(p)))
                .collect();
            self.profiles.retain(|choice| !stored.contains(choice));
        }
    }

    /// Forgets what says what is stored again. `in_use` is what the Regions field shows.
    pub fn prune(&mut self, stored: &AwsSettings, in_use: &str, decimal_sign: char) {
        if self.sending > 0 {
            return;
        }
        let same = |text: &Option<String>, core: &str| text.as_deref() == Some(core);
        if same(&self.regions, in_use) {
            self.regions = None;
        }
        if same(&self.tag_key, &stored.tag_key) {
            self.tag_key = None;
        }
        if same(&self.tag_value, &stored.tag_value) {
            self.tag_value = None;
        }
        if same(
            &self.amount,
            &amount_text(stored.cost_min_usd, decimal_sign),
        ) {
            self.amount = None;
        }
        if self.alarms == Some(stored.alarms) {
            self.alarms = None;
        }
        if self.costs == Some(stored.costs) {
            self.costs = None;
        }
        if self.cost_profiles.as_ref() == Some(&stored.cost_profiles) {
            self.cost_profiles = None;
        }
    }

    /// A save that found nothing to send: what only said what is stored is forgotten.
    pub fn nothing_to_send(&mut self, sent: &AwsDraft) {
        // While another save runs, what is stored is about to change.
        if self.sending == 0 {
            self.saved(sent);
        }
    }

    /// Nothing to save.
    pub fn is_empty(&self) -> bool {
        let unsaved = AwsDraft {
            kept: vec![],
            sending: 0,
            ..self.clone()
        };
        unsaved == AwsDraft::default()
    }

    /// Whether a profile's switch is on: the owner's unsaved choice, else what was saved last
    /// and Core has not answered about, else Core's.
    pub fn on(&self, profile: &AwsProfile) -> bool {
        let chosen = self.profiles.iter().find(|(n, _)| *n == profile.name);
        chosen.map_or_else(|| self.stored_on(profile), |(_, on)| *on)
    }

    fn stored_on(&self, profile: &AwsProfile) -> bool {
        let kept = self.kept.iter().find(|(n, _)| *n == profile.name);
        kept.map_or(profile.on, |(_, on)| *on)
    }

    /// The switch of `name`. Switching on a profile whose account another one is on for swaps the
    /// two, in the profiles asked about costs too. What is as stored again is no change.
    pub fn switch(
        &mut self,
        profiles: &[AwsProfile],
        cost_profiles: &[String],
        name: &str,
        on: bool,
    ) {
        let Some(profile) = profiles.iter().find(|p| p.name == name) else {
            return;
        };
        let others: Vec<&str> = profiles
            .iter()
            .filter(|p| on && p.name != name && p.account_id == profile.account_id && self.on(p))
            .map(|p| p.name.as_str())
            .collect();
        self.choose(name, on);
        for other in &others {
            self.choose(other, false);
        }
        let mut chosen = self
            .cost_profiles
            .clone()
            .unwrap_or_else(|| cost_profiles.to_vec());
        for other in others {
            if let Some(at) = chosen.iter().position(|n| n == other) {
                if chosen.iter().any(|n| n == name) {
                    chosen.remove(at);
                } else {
                    chosen[at] = name.to_string();
                }
            }
        }
        let sending = self.sending > 0;
        self.cost_profiles = Some(chosen).filter(|c| sending || c != cost_profiles);
        let stored: Vec<(String, bool)> = profiles
            .iter()
            .map(|p| (p.name.clone(), self.stored_on(p)))
            .collect();
        self.profiles
            .retain(|choice| sending || !stored.contains(choice));
    }

    fn choose(&mut self, name: &str, on: bool) {
        match self.profiles.iter_mut().find(|(n, _)| n == name) {
            Some(choice) => choice.1 = on,
            None => self.profiles.push((name.to_string(), on)),
        }
    }

    /// What Save sends: what differs from what is stored. Err: why nothing can be saved.
    pub fn changes(
        &self,
        stored: &AwsSettings,
        decimal_sign: char,
    ) -> Result<Vec<AwsChange>, &'static str> {
        let amount = match &self.amount {
            Some(typed) => Some(parse_amount(typed, decimal_sign).ok_or(AMOUNT_PROBLEM)?),
            None => None,
        };
        let profiles = self.profiles.iter().map(|(name, on)| AwsChange::Profile {
            name: name.clone(),
            on: *on,
        });
        let mut changes: Vec<AwsChange> = profiles.collect();
        let trimmed = |text: &Option<String>| text.as_deref().map(|t| t.trim().to_string());
        let regions = self.regions.as_deref().map(regions_from);
        changes.extend(
            [
                regions
                    .filter(|r| *r != stored.regions)
                    .map(AwsChange::Regions),
                self.alarms
                    .filter(|a| *a != stored.alarms)
                    .map(AwsChange::Alarms),
                trimmed(&self.tag_key)
                    .filter(|t| *t != stored.tag_key)
                    .map(AwsChange::TagKey),
                trimmed(&self.tag_value)
                    .filter(|t| *t != stored.tag_value)
                    .map(AwsChange::TagValue),
                self.costs
                    .filter(|c| *c != stored.costs)
                    .map(AwsChange::Costs),
                self.cost_profiles
                    .clone()
                    .filter(|c| *c != stored.cost_profiles)
                    .map(AwsChange::CostProfiles),
                amount
                    .filter(|a| *a != stored.cost_min_usd)
                    .map(AwsChange::CostMin),
            ]
            .into_iter()
            .flatten(),
        );
        Ok(changes)
    }

    /// Core has `sent`: its answer counts again. What was changed while it was being saved stays.
    pub fn saved(&mut self, sent: &AwsDraft) {
        fn drop_sent<T: PartialEq>(now: &mut Option<T>, sent: &Option<T>) {
            if now == sent {
                *now = None;
            }
        }
        self.sending = self.sending.saturating_sub(1);
        for (name, on) in &sent.profiles {
            self.kept.retain(|(n, _)| n != name);
            self.kept.push((name.clone(), *on));
        }
        self.profiles.retain(|c| !sent.profiles.contains(c));
        drop_sent(&mut self.regions, &sent.regions);
        drop_sent(&mut self.alarms, &sent.alarms);
        drop_sent(&mut self.tag_key, &sent.tag_key);
        drop_sent(&mut self.tag_value, &sent.tag_value);
        drop_sent(&mut self.costs, &sent.costs);
        drop_sent(&mut self.cost_profiles, &sent.cost_profiles);
        drop_sent(&mut self.amount, &sent.amount);
    }
}

/// Profiles are chosen for costs, and none of them is on.
pub fn none_on(chosen: &[String], on: &[String]) -> bool {
    !chosen.is_empty() && !chosen.iter().any(|n| on.contains(n))
}

/// A sentence with `commands` in backticks as it is shown: without them, and where they were.
pub fn code_spans(text: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let pieces: Vec<&str> = text.split('`').collect();
    if pieces.len() % 2 == 0 {
        return (text.to_string(), vec![]);
    }
    let (mut plain, mut spans) = (String::new(), vec![]);
    for (at, piece) in pieces.iter().enumerate() {
        if at % 2 == 1 {
            spans.push(plain.len()..plain.len() + piece.len());
        }
        plain.push_str(piece);
    }
    (plain, spans)
}

/// "1234…9012".
pub fn short_account(id: &str) -> String {
    let digits: Vec<char> = id.chars().collect();
    if digits.len() <= 8 {
        return id.to_string();
    }
    let part = |range: &[char]| range.iter().collect::<String>();
    format!(
        "{}\u{2026}{}",
        part(&digits[..4]),
        part(&digits[digits.len() - 4..])
    )
}

/// The quiet lines under a profile's name.
pub fn profile_lines(profile: &AwsProfile) -> String {
    let mut lines = short_account(&profile.account_id);
    if let Some(other) = &profile.same_as {
        lines += &format!(" \u{b7} Same account as {other}");
    }
    lines
}

/// The profiles that are asked about costs, of those that are on: name, ticked, and whether the
/// tick can be changed. The last one stays, because an empty list means all of them.
pub fn cost_rows(chosen: &[String], on: &[String]) -> Vec<(String, bool, bool)> {
    let ticked = |name: &String| chosen.is_empty() || chosen.contains(name);
    let count = on.iter().filter(|n| ticked(n)).count();
    on.iter()
        .map(|name| (name.clone(), ticked(name), !(ticked(name) && count == 1)))
        .collect()
}

/// `cost_profiles` after one tick. Names of profiles that are off are kept.
pub fn tick_cost(chosen: &[String], on: &[String], name: &str, ticked: bool) -> Vec<String> {
    let mut next = if chosen.is_empty() {
        on.to_vec()
    } else {
        chosen.to_vec()
    };
    if !ticked {
        next.retain(|n| n != name);
    } else if !next.iter().any(|n| n == name) {
        next.push(name.to_string());
    }
    let all = on.iter().all(|n| next.contains(n)) && next.iter().all(|n| on.contains(n));
    if all {
        next.clear();
    }
    next
}

/// An amount as the owner's locale writes it: digits with at most one point, or one comma where
/// that is the locale's decimal sign. A sign before exactly three digits could also separate the
/// thousands, so that is refused.
pub fn parse_amount(text: &str, decimal_sign: char) -> Option<f64> {
    let text = text.trim();
    let text = match decimal_sign {
        ',' => text.replace(',', "."),
        _ => text.to_string(),
    };
    let plain = text.chars().all(|c| c.is_ascii_digit() || c == '.');
    let thousands = text
        .split_once('.')
        .is_some_and(|(_, after)| after.len() == 3);
    let amount: f64 = text.parse().ok().filter(|_| plain && !thousands)?;
    amount.is_finite().then_some(amount)
}

/// The stored amount, as the owner's locale writes it.
pub fn amount_text(amount: f64, decimal_sign: char) -> String {
    format!("{amount}").replace('.', &decimal_sign.to_string())
}

pub fn regions_from(text: &str) -> Vec<String> {
    let mut regions: Vec<String> = vec![];
    for name in text.split([',', ' ']).filter(|n| !n.is_empty()) {
        if !regions.iter().any(|r| r == name) {
            regions.push(name.to_string());
        }
    }
    regions
}

/// The line under the tag.
pub fn alarm_line(tag_key: &str, round_seconds: Option<u64>) -> Option<String> {
    let every = round_seconds.map(|seconds| {
        let minutes = (seconds + 30) / 60;
        let unit = if minutes == 1 { "minute" } else { "minutes" };
        format!("Checked about every {minutes} {unit}")
    });
    match (tag_key.is_empty(), every) {
        (true, Some(every)) => Some(format!("{NO_TAG} {every}")),
        (true, None) => Some(NO_TAG.into()),
        (false, every) => every,
    }
}

/// What the cost checks cost and when the next one is, both as Core says.
pub fn cost_line<Z: TimeZone>(
    per_month: f64,
    next: Option<DateTime<chrono::Utc>>,
    now: &DateTime<Z>,
) -> String
where
    Z::Offset: fmt::Display,
{
    let cost = format!("Once a day: about ${per_month:.2} a month.");
    let Some(next) = next else {
        return cost;
    };
    let next = next.with_timezone(&now.timezone());
    let days = (next.date_naive() - now.date_naive()).num_days();
    let day = match days {
        0 => "today".to_string(),
        1 => "tomorrow".to_string(),
        _ => next.format("%-d %b").to_string(),
    };
    format!("{cost} Next: {day}, {}", next.format("%H:%M"))
}

/// The commands of the expired logins, each once.
pub fn commands(entry: Option<&ConnectorStatus>, profiles: &[AwsProfile]) -> Vec<String> {
    let mut commands: Vec<String> = vec![];
    let of_profiles = profiles.iter().filter(|p| p.on).map(|p| p.command.as_ref());
    let of_entry = entry.and_then(|e| e.command.as_ref());
    for command in of_profiles.chain([of_entry]).flatten() {
        if !commands.contains(command) {
            commands.push(command.clone());
        }
    }
    commands
}

/// Those of the rows above the Inbox: only while AWS is connected.
pub fn login_commands(entry: Option<&ConnectorStatus>, profiles: &[AwsProfile]) -> Vec<String> {
    match entry {
        Some(entry) if entry.is_set => commands(Some(entry), profiles),
        _ => vec![],
    }
}

pub fn login_line(command: &str) -> String {
    format!("Your AWS login has expired. Run {command}")
}

/// What the empty Inbox says: without any source, and with sources that have sent nothing.
pub fn empty_words(yumdrake: bool, aws: bool) -> (&'static str, &'static str) {
    match (yumdrake, aws) {
        (false, false) => (
            "Turn on Jira, GitHub or Slack to get tickets, pull requests and marked Slack messages here.",
            "New tickets, review requests and marked Slack messages appear here as the sources are polled.",
        ),
        (false, true) => (
            "Turn on Jira, GitHub, Slack or AWS to get tickets, pull requests, marked Slack messages, alarms and unusual costs here.",
            "New tickets, review requests, marked Slack messages, AWS alarms and unusual costs appear here as the sources are polled.",
        ),
        (true, false) => (
            "Enable Jira, GitHub, Slack or Yumdrake in Settings to see assigned tickets, review requests, marked Slack messages and your failed runs here.",
            "New Jira tickets, GitHub review requests, marked Slack messages and your failed Yumdrake runs show up here. Nothing starts until you send an item to an agent.",
        ),
        (true, true) => (
            "Enable Jira, GitHub, Slack, Yumdrake or AWS in Settings to see assigned tickets, review requests, marked Slack messages, your failed runs, alarms and unusual costs here.",
            "New Jira tickets, GitHub review requests, marked Slack messages, your failed Yumdrake runs and AWS alarms and unusual costs show up here. Nothing starts until you send an item to an agent.",
        ),
    }
}

#[cfg(test)]
mod tests;
