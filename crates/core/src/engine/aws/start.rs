//! Starting an agent on an alarm or a cost: its brief, made from what Core has stored, and the
//! repository it was last started in. Nothing is added to the agent's environment: it uses the
//! owner's profile by its name.

use crate::engine::Engine;
use chrono::NaiveDateTime;
use std::path::PathBuf;
use switchyard_intake::aws::{Alarm, AlarmKind, Anomaly, AskedProfile};
use switchyard_intake::brief;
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
        let Some((asked, _)) = cost_ids(item) else {
            return Some(item.external_id.clone());
        };
        let anomaly = self.kept_anomaly(item)?;
        let account = anomaly.account().unwrap_or(asked);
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

/// What is added to the brief of an agent on another computer.
pub(in crate::engine) const ON_A_HOST: &str =
    "If this computer has no such profile, say so and stop.\n";

/// The account that was asked and the anomaly's id, of a cost item.
fn cost_ids(item: &SourceItem) -> Option<(&str, &str)> {
    item.external_id.strip_prefix("cost/")?.split_once('/')
}

fn fact<'a>(item: &'a SourceItem, label: &str) -> Option<&'a str> {
    let facts = &item.detail.as_ref()?.facts;
    let found = facts.iter().find(|f| f.label == label)?;
    Some(found.text.as_str())
}

/// The profile an item names for its account; a bare account number is none.
fn named_profile(item: &SourceItem) -> Option<&str> {
    let number = |text: &str| text.len() == 12 && text.chars().all(|c| c.is_ascii_digit());
    fact(item, "Account").filter(|name| !number(name))
}

/// The owner's profile for `account`, as the configuration has it now.
fn profile_of<'a>(profiles: &'a [SsoProfile], account: &str) -> Option<&'a str> {
    let found = profiles.iter().find(|p| p.account_id == account)?;
    Some(found.name.as_str())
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
fn item_brief(item: &SourceItem, profile: Option<&str>) -> String {
    let mut out = brief::render(item, &[]);
    out.push('\n');
    if let Some(profile) = profile {
        let profile: String = profile.chars().filter(|c| !c.is_control()).collect();
        out.push_str(&format!("Use the AWS profile {profile}.\n"));
    }
    out.push_str("Find the cause. Change nothing in AWS; propose a change to the code.\n");
    out
}

/// The alarm as its item holds it.
fn alarm_brief(item: &SourceItem, profiles: &[SsoProfile]) -> String {
    // arn:aws:cloudwatch:REGION:ACCOUNT:alarm:NAME
    let mut parts = item.external_id.split(':').skip(3);
    let region = parts.next().unwrap_or_default();
    let account = parts.next().unwrap_or_default();
    let profile = profile_of(profiles, account).or_else(|| named_profile(item));
    let (Some(profile), Some(_)) = (profile, &item.detail) else {
        return item_brief(item, profile);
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
    brief::render_alarm(&alarm, profile)
}

fn cost_brief(item: &SourceItem, kept: Option<&Anomaly>, profiles: &[SsoProfile]) -> String {
    let asked = cost_ids(item).map_or("", |(account, _)| account);
    let Some(anomaly) = kept else {
        let profile = named_profile(item).or_else(|| profile_of(profiles, asked));
        return item_brief(item, profile);
    };
    // The account that spent most, when it is not the one that was asked.
    let other = anomaly.account().filter(|account| *account != asked);
    let spent = other.and_then(|a| profile_of(profiles, a).or_else(|| named_profile(item)));
    // The item names the profile that was asked only when that account spent most.
    let own = (anomaly.account() == Some(asked)).then(|| named_profile(item));
    let asked_name = profile_of(profiles, asked).or(own.flatten());
    let Some(name) = spent.or(asked_name) else {
        return item_brief(item, None);
    };
    let asked = AskedProfile {
        profile: asked_name.unwrap_or(name).into(),
        account_id: asked.into(),
    };
    brief::render_anomaly(anomaly, &asked, spent)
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

    #[test]
    fn no_profile_is_made_up() {
        let (item, anomaly) = cost("222222222222");
        for kept in [Some(&anomaly), None] {
            let brief = cost_brief(&item, kept, &[]);
            assert!(!brief.contains("Use the AWS profile"), "{brief}");
            assert!(brief.contains("Change nothing in AWS"), "{brief}");
        }
    }

    #[test]
    fn markdown_of_a_body_is_read_back_as_it_was() {
        assert_eq!(
            unescaped("\\# a \\[b\\] \\\\ c 1\\. d\\_ e \\x"),
            "# a [b] \\ c 1. d_ e \\x"
        );
    }
}
