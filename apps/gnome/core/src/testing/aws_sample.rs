//! Invented AWS profiles, alarms and costs, and how the fake Core answers about them.

use super::fake_core::COMMAND_MARK;
use super::FakeData;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use switchyard_proto::{
    error_code, AwsProfileChoice, AwsProfiles, ConnectorState, ConnectorStatus, Event, SourceItem,
    SourceKind,
};

/// The answer of the contract's fixture: four profiles of three accounts, one login expired.
pub fn aws_profiles() -> AwsProfiles {
    let mut answer: AwsProfiles = serde_json::from_str(include_str!(
        "../../../../../crates/proto/tests/fixtures/aws_profiles.json"
    ))
    .expect("the fixture");
    // Tomorrow, whenever this runs.
    answer.next_cost_check = Some(Utc::now() + Duration::hours(24));
    answer
}

/// One alarm and one cost, as Core lays them out.
pub fn aws_items() -> [SourceItem; 2] {
    let item = |value: Value, minutes: i64| {
        let mut item: SourceItem = serde_json::from_value(value).expect("sample item");
        item.updated_at = Utc::now() - Duration::minutes(minutes);
        item
    };
    let alarm = item(
        json!({
            "id": "item-aws-alarm", "source": "aws",
            "external_id": "arn:aws:cloudwatch:eu-west-1:111111111111:alarm:orders-5xx-rate",
            "url": "https://eu-west-1.console.aws.amazon.com/cloudwatch/home?region=eu-west-1#alarmsV2:alarm/orders-5xx-rate",
            "title": "orders-5xx-rate",
            "body": "production \u{b7} eu-west-1\n\nThreshold crossed: 3 datapoints were greater than 5.0",
            "status": "ALARM", "seen": false, "dismissed": false, "updated_at": "2026-12-25T13:58:00Z",
            "detail": {"type_label": "Alarm", "chips": [{"text": "Alarm", "tone": "bad"}],
                "facts": [{"label": "Account", "text": "production"}, {"label": "Region", "text": "eu-west-1"},
                    {"label": "Description", "text": "More than 1% of the requests to the orders service have failed for five minutes. Look at the last deployment first."},
                    {"label": "Rule", "text": "5XXError > 5 for 3 minutes"},
                    {"label": "Since", "text": "2026-12-25 11:58 UTC"}],
                "sections": []}
        }),
        7,
    );
    let cost = item(
        json!({
            "id": "item-aws-cost", "source": "aws",
            "external_id": "cost/111111111111/0f1e2d3c-anomaly",
            "url": "https://us-east-1.console.aws.amazon.com/cost-management/home#/anomaly-detection",
            "title": "Amazon EC2 costs more than usual",
            "body": "production \u{b7} eu-central-1 \u{b7} since 23 December",
            "status": "open", "seen": false, "dismissed": false, "updated_at": "2026-12-23T09:00:00Z",
            "detail": {"type_label": "Cost", "chips": [{"text": "$42.10", "tone": "attention"}],
                "facts": [{"label": "Account", "text": "production"}, {"label": "Service", "text": "Amazon EC2"},
                          {"label": "Region", "text": "eu-central-1"}],
                "sections": []}
        }),
        2 * 24 * 60,
    );
    [alarm, cost]
}

/// A Core with `aws_inbox`, connected, with the profiles of the fixture, an alarm and a cost.
pub fn enable_aws(data: &mut FakeData) {
    data.aws = Some(aws_profiles());
    let entry = ConnectorStatus {
        name: "aws".into(),
        is_set: true,
        state: ConnectorState::Connected,
        ..ConnectorStatus::default()
    };
    data.connectors.get_or_insert_with(Vec::new).push(entry);
    data.settings.enabled_sources.push(SourceKind::Aws);
    data.settings.aws.tag_key = "switchyard".into();
    // As the fixture has it: the owner switched the sandbox off.
    data.settings.aws.profiles = vec![AwsProfileChoice {
        name: "sandbox".into(),
        on: false,
    }];
    data.inbox.extend(aws_items());
}

/// Core's rule of who is on, after the owner's choices changed.
pub(super) fn apply_settings(data: &mut FakeData) {
    let Some(aws) = &mut data.aws else { return };
    let settings = &data.settings.aws;
    let chosen = |name: &str| {
        settings
            .profiles
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.on)
    };
    let mut accounts: Vec<(String, String)> = vec![];
    let ids: Vec<String> = aws.profiles.iter().map(|p| p.account_id.clone()).collect();
    for id in ids {
        if accounts.iter().any(|(a, _)| *a == id) {
            continue;
        }
        let same = || aws.profiles.iter().filter(|p| p.account_id == id);
        let winner = same()
            .find(|p| chosen(&p.name) == Some(true))
            .or_else(|| same().next().filter(|p| chosen(&p.name) != Some(false)));
        if let Some(winner) = winner {
            accounts.push((id.clone(), winner.name.clone()));
        }
    }
    for profile in &mut aws.profiles {
        let winner = accounts
            .iter()
            .find(|(id, _)| *id == profile.account_id)
            .map(|(_, name)| name.clone());
        profile.on = winner.as_deref() == Some(profile.name.as_str());
        profile.same_as = winner.filter(|_| !profile.on);
    }
}

pub(super) fn connect(
    data: &mut FakeData,
    params: &Value,
    events: &mut Vec<Event>,
) -> Result<Value, (i64, String)> {
    let Some(aws) = &data.aws else {
        return Err((error_code::METHOD_NOT_FOUND, "method not found".into()));
    };
    if params.get("token").is_some() {
        return Err((error_code::INVALID_PARAMS, "aws takes no token".into()));
    }
    let on: Vec<_> = aws.profiles.iter().filter(|p| p.on).collect();
    if on.is_empty() {
        let words = "No SSO profile found. Run `aws configure sso`.";
        return Err((error_code::CONNECTOR_REFUSED, words.into()));
    }
    if let Some(command) = on[0].command.as_ref() {
        if on.iter().all(|p| p.command.is_some()) {
            let words = "The SSO login is expired.";
            let message = format!("{command}{COMMAND_MARK}{words}");
            return Err((error_code::CONNECTOR_REFUSED, message));
        }
    }
    let entry = ConnectorStatus {
        name: "aws".into(),
        is_set: true,
        state: ConnectorState::Connected,
        ..ConnectorStatus::default()
    };
    let list = data.connectors.get_or_insert_with(Vec::new);
    list.retain(|c| c.name != "aws");
    list.push(entry.clone());
    if !data.settings.enabled_sources.contains(&SourceKind::Aws) {
        data.settings.enabled_sources.push(SourceKind::Aws);
    }
    events.push(Event::ConnectorsChanged {});
    Ok(json!(entry))
}
