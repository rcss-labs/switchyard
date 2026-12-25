//! Starting an agent on an alarm or a cost: its brief, made from what Core has stored, and the
//! repository it was last started in. Nothing is added to the agent's environment: it uses the
//! owner's profile by its name.

use crate::engine::Engine;
use chrono::NaiveDateTime;
use std::path::PathBuf;
use switchyard_intake::aws::{Alarm, AlarmKind, Anomaly, AskedProfile};
use switchyard_intake::brief::{self, Spender};
use switchyard_proto::{SourceItem, SourceKind, LOCAL_HOST};
use switchyard_secrets::SsoProfile;
use switchyard_workspace::expand_tilde;

/// What `job_repos` keeps AWS under, where a Yumdrake job has its server.
const REMEMBERED_AS: &str = "aws";

impl Engine {
    /// The brief of an agent on an AWS item.
    pub(in crate::engine) async fn aws_brief(&self, item: &SourceItem) -> String {
        let profiles = self.aws_asked();
        if item.external_id.starts_with("cost/") {
            cost_brief(item, self.kept_anomaly(item).as_ref(), &profiles)
        } else {
            alarm_brief(item, &profiles)
        }
    }

    /// The anomaly of a cost item, while it is stored.
    fn kept_anomaly(&self, item: &SourceItem) -> Option<Anomaly> {
        let (account, id) = cost_ids(item)?;
        let rows = self.store.anomalies().unwrap_or_else(|e| {
            tracing::warn!("the unusual costs cannot be read: {e}");
            Vec::new()
        });
        let row = rows
            .into_iter()
            .find(|r| r.account == account && r.id == id)?;
        serde_json::from_str(&row.data).ok()
    }

    /// What a repository is remembered for: an alarm, or an account and a service.
    fn aws_repository_key(&self, item: &SourceItem) -> Option<String> {
        if item.source != SourceKind::Aws {
            return None;
        }
        if cost_ids(item).is_none() {
            return Some(item.external_id.clone());
        }
        let anomaly = self.kept_anomaly(item)?;
        let account = anomaly.account()?;
        (!anomaly.service.is_empty()).then(|| format!("{account}/{}", anomaly.service))
    }

    /// An agent started in a worktree for this item.
    pub(in crate::engine) fn remember_aws_repository(
        &self,
        item: &SourceItem,
        host: &str,
        path: &str,
    ) {
        // Suggestions are of this computer's repositories.
        let Some(key) = self.aws_repository_key(item).filter(|_| host == LOCAL_HOST) else {
            return;
        };
        if let Err(e) = self.store.remember_job_repo(REMEMBERED_AS, &key, path) {
            tracing::warn!("the repository of an AWS item cannot be remembered: {e}");
        }
    }

    /// The repository remembered for this item, while it is there, and why it is suggested.
    pub(in crate::engine) fn remembered_aws_repository(
        &self,
        item: &SourceItem,
    ) -> Option<(PathBuf, &'static str)> {
        let key = self.aws_repository_key(item)?;
        let path = self.store.job_repo(REMEMBERED_AS, &key).ok().flatten()?;
        let there = expand_tilde(&path, &self.cfg.home).join(".git").exists();
        let why = match cost_ids(item) {
            Some(_) => "Used last time for this service",
            None => "Used last time for this alarm",
        };
        there.then(|| (PathBuf::from(path), why))
    }
}

/// The brief of an agent on another computer, whose profiles and logins are its own.
pub(in crate::engine) fn for_a_host(brief: String) -> String {
    // Nothing is said of a profile where none is named. The end of a brief is Core's own words.
    if brief.ends_with(brief::NO_PROFILE) {
        return brief;
    }
    brief + "If this computer has no such profile, say so and stop.\n"
}

/// The account that was asked and the anomaly's id, of a cost item.
fn cost_ids(item: &SourceItem) -> Option<(&str, &str)> {
    item.external_id.strip_prefix("cost/")?.split_once('/')
}

fn fact<'a>(item: &'a SourceItem, label: &str) -> Option<&'a str> {
    let facts = &item.detail.as_ref()?.facts;
    let found = facts.iter().find(|f| f.label == label)?;
    Some(found.text.as_str())
}

/// The profile that is on for `account`, as the configuration has it now. A name that an item
/// or a row holds is not one: the owner may have switched it off or given it away since.
fn profile_of<'a>(profiles: &'a [SsoProfile], account: &str) -> Option<&'a str> {
    let found = profiles.iter().find(|p| p.account_id == account)?;
    Some(found.name.as_str())
}

fn is_account(text: &str) -> bool {
    text.len() == 12 && text.bytes().all(|b| b.is_ascii_digit())
}

/// Plain text of the Markdown that an item's body is: every backslash before a sign was added.
fn unescaped(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut chars = markdown.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(next) if c == '\\' && next.is_ascii_punctuation() => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    out
}

/// The brief of an item without more than it holds itself.
fn item_brief(item: &SourceItem, profile: Option<&str>, spender: Spender) -> String {
    let mut out = brief::render(item, &[]);
    out.push_str(&brief::aws_closing(profile.unwrap_or_default(), spender));
    out
}

/// The alarm as its item holds it.
fn alarm_brief(item: &SourceItem, profiles: &[SsoProfile]) -> String {
    // arn:aws:cloudwatch:REGION:ACCOUNT:alarm:NAME
    let mut parts = item.external_id.split(':').skip(3);
    let region = parts.next().unwrap_or_default();
    let account = parts.next().unwrap_or_default();
    let profile = profile_of(profiles, account);
    let Some(detail) = &item.detail else {
        return item_brief(item, profile, Spender::Known);
    };
    let since = fact(item, "Since")
        .and_then(|text| NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M UTC").ok());
    let reason = item
        .body
        .split_once("\n\n")
        .map_or("", |(_, reason)| reason);
    let alarm = Alarm {
        arn: item.external_id.clone(),
        name: item.title.clone(),
        description: fact(item, "Description").unwrap_or_default().into(),
        account_id: account.into(),
        region: region.into(),
        // Not in the brief.
        kind: AlarmKind::Metric,
        reason: unescaped(reason),
        since: since.map(|at| at.and_utc()),
        rule: fact(item, "Rule").unwrap_or_default().into(),
    };
    // A round says so on the item, which stays while an agent works on it.
    let ok_again = detail.chips.iter().any(|chip| chip.text == "OK again");
    let state = if ok_again { "OK again" } else { "ALARM" };
    brief::render_alarm_in_state(&alarm, profile.unwrap_or_default(), state)
}

fn cost_brief(item: &SourceItem, kept: Option<&Anomaly>, profiles: &[SsoProfile]) -> String {
    let asked = cost_ids(item).map_or("", |(account, _)| account);
    let asked_name = profile_of(profiles, asked);
    let Some(anomaly) = kept else {
        return cost_item_brief(item, asked_name, profiles);
    };
    let spent = anomaly.account().and_then(|a| profile_of(profiles, a));
    let asked = AskedProfile {
        profile: asked_name.unwrap_or_default().into(),
        account_id: asked.into(),
    };
    brief::render_anomaly(anomaly, &asked, spent)
}

/// The brief of a cost whose anomaly is gone: its item says which account spent most, by number
/// or by the name a profile of it had.
fn cost_item_brief(item: &SourceItem, asked: Option<&str>, profiles: &[SsoProfile]) -> String {
    let Some(account) = fact(item, "Account") else {
        // AWS named none.
        return item_brief(item, asked, Spender::NotNamed);
    };
    let spent = match is_account(account) {
        true => profile_of(profiles, account),
        false => profiles
            .iter()
            .find(|p| p.name == account)
            .map(|p| p.name.as_str()),
    };
    match spent {
        Some(profile) => item_brief(item, Some(profile), Spender::Known),
        None if is_account(account) => item_brief(item, asked, Spender::NoProfile(account)),
        None => item_brief(item, asked, Spender::Unknown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use switchyard_intake::aws::{anomaly_item, Cause};
    use switchyard_secrets::SsoLogin;

    fn profile(name: &str, account: &str) -> SsoProfile {
        SsoProfile {
            name: name.into(),
            account_id: account.into(),
            region: None,
            login: SsoLogin::Session("work".into()),
        }
    }

    /// An anomaly asked of `111111111111`, and its item as a round would store it.
    fn cost(spent_by: &str) -> (SourceItem, Anomaly) {
        let anomaly = Anomaly {
            id: "a1".into(),
            service: "Amazon EC2".into(),
            start: NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
            end: None,
            impact_usd: 42.1,
            causes: vec![Cause {
                account_id: spent_by.into(),
                contribution_usd: 40.0,
                ..Cause::default()
            }],
            monitor_arn: String::new(),
        };
        let asked = AskedProfile {
            profile: "payer".into(),
            account_id: "111111111111".into(),
        };
        (anomaly_item(&anomaly, &asked, None), anomaly)
    }

    #[test]
    fn a_cost_is_given_the_profile_of_the_account_that_spent_it() {
        let (item, anomaly) = cost("222222222222");
        let both = [
            profile("payer", "111111111111"),
            profile("staging", "222222222222"),
        ];
        let brief = cost_brief(&item, Some(&anomaly), &both);
        assert!(brief.contains("Use the AWS profile staging.\n"), "{brief}");
        assert!(!brief.contains("There is no profile"), "{brief}");

        let brief = cost_brief(&item, Some(&anomaly), &both[..1]);
        assert!(
            brief.contains(
                "Use the AWS profile payer.\nThere is no profile for account 222222222222, which \
                 spent most: payer is the profile that was asked about costs.\n"
            ),
            "{brief}"
        );
    }

    #[test]
    fn a_cost_of_no_named_account_gets_the_profile_that_was_asked() {
        let (item, anomaly) = cost("");
        let brief = cost_brief(&item, Some(&anomaly), &[profile("payer", "111111111111")]);
        assert!(
            brief.contains(
                "Use the AWS profile payer.\nAWS did not name the account that spent it: payer"
            ),
            "{brief}"
        );
    }

    const STOP: &str = "\nNo AWS profile for this account is switched on. Say so and stop.\n";

    #[test]
    fn no_profile_is_made_up() {
        // The item still names a profile that was on when it was made.
        let (_, anomaly) = cost("222222222222");
        let asked = AskedProfile {
            profile: "payer".into(),
            account_id: "111111111111".into(),
        };
        let item = anomaly_item(&anomaly, &asked, Some("staging"));
        for kept in [Some(&anomaly), None] {
            let brief = cost_brief(&item, kept, &[]);
            assert!(!brief.contains("Use the AWS profile"), "{brief}");
            assert!(brief.ends_with(STOP), "{brief}");
        }
    }

    #[test]
    fn an_old_name_in_an_item_never_beats_the_profiles_that_are_on() {
        let (_, anomaly) = cost("222222222222");
        let asked = AskedProfile {
            profile: "payer".into(),
            account_id: "111111111111".into(),
        };
        let item = anomaly_item(&anomaly, &asked, Some("gone"));
        let payer = [profile("payer", "111111111111")];
        for kept in [Some(&anomaly), None] {
            let brief = cost_brief(&item, kept, &payer);
            assert!(!brief.contains("gone."), "{brief}");
            assert!(brief.contains("\nUse the AWS profile payer.\n"), "{brief}");
            assert!(
                brief.contains("payer is the profile that was asked about costs."),
                "{brief}"
            );
        }
        let both = [
            profile("payer", "111111111111"),
            profile("new", "222222222222"),
        ];
        let brief = cost_brief(&item, Some(&anomaly), &both);
        assert!(brief.contains("\nUse the AWS profile new.\n"), "{brief}");
    }

    #[test]
    fn without_stored_details_the_account_the_item_names_is_the_one_concerned() {
        let (_, anomaly) = cost("222222222222");
        let asked = AskedProfile {
            profile: "payer".into(),
            account_id: "111111111111".into(),
        };
        // No profile had the account when the item was made: it names the number.
        let item = anomaly_item(&anomaly, &asked, None);
        let payer = [profile("payer", "111111111111")];
        let brief = cost_brief(&item, None, &payer);
        assert!(
            brief.contains("There is no profile for account 222222222222, which spent most: payer"),
            "{brief}"
        );
        let both = [
            profile("payer", "111111111111"),
            profile("new", "222222222222"),
        ];
        let brief = cost_brief(&item, None, &both);
        assert!(brief.contains("\nUse the AWS profile new.\n"), "{brief}");
    }

    #[test]
    fn an_alarm_is_given_only_a_profile_that_is_on() {
        let alarm = Alarm {
            arn: "arn:aws:cloudwatch:eu-west-1:111111111111:alarm:a".into(),
            name: "a".into(),
            description: String::new(),
            account_id: "111111111111".into(),
            region: "eu-west-1".into(),
            kind: AlarmKind::Metric,
            reason: String::new(),
            since: None,
            rule: "r".into(),
        };
        let mut item = switchyard_intake::aws::alarm_item(&alarm, "old", chrono::Utc::now());
        let other = [profile("other", "222222222222")];
        for detail in [item.detail.clone(), None] {
            item.detail = detail;
            let brief = alarm_brief(&item, &other);
            assert!(!brief.contains("Use the AWS profile"), "{brief}");
            assert!(brief.ends_with(STOP), "{brief}");
            assert_eq!(for_a_host(brief.clone()), brief);
        }
        let brief = alarm_brief(&item, &[profile("new", "111111111111")]);
        assert!(brief.contains("\nUse the AWS profile new.\n"), "{brief}");
        assert!(for_a_host(brief).ends_with("has no such profile, say so and stop.\n"));
    }

    #[test]
    fn markdown_of_a_body_is_read_back_as_it_was() {
        assert_eq!(
            unescaped("\\# a \\[b\\] \\\\ c 1\\. d\\_ e \\x"),
            "# a [b] \\ c 1. d_ e \\x"
        );
    }
}
