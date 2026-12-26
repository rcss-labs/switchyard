//! `telemetry.*` of the fake Core (docs/api.md, "Telemetry"): it answers what a test or a
//! screenshot put there, and refuses an address as Core does.

use super::fake_core::FakeData;
use serde_json::{json, Value};
use switchyard_proto::{endpoint_problem, error_code, method, TelemetrySettings};

type Answer = Result<Value, (i64, String)>;

#[derive(Debug, Clone)]
pub struct FakeTelemetry {
    /// What `telemetry.status` answers, as it is sent: a test can put in words of a newer version.
    pub status: Value,
    /// The body of `telemetry.preview`.
    pub body: String,
    /// What `telemetry.test` answers.
    pub tested: Value,
    /// What a newer Core has in the setting besides, in `settings.get`.
    pub newer: Value,
}

/// A Core with `telemetry`, switched off.
pub fn enable_telemetry(data: &mut FakeData) {
    data.telemetry = Some(FakeTelemetry {
        status: json!({
            "state": "off", "figures": 0, "without_names": false,
            "tools": [
                {"agent": "claude", "sends_itself": false, "why": "", "leaves": []},
                {"agent": "codex", "sends_itself": false, "why": "", "leaves": []},
            ],
        }),
        body: r#"{"resourceMetrics":[{"scopeMetrics":[]}]}"#.into(),
        tested: json!({"ok": true, "answer": "200 {}"}),
        newer: Value::Null,
    });
}

pub(super) fn answer(data: &mut FakeData, name: &str, params: &Value) -> Option<Answer> {
    let fake = data.telemetry.as_ref()?;
    match name {
        method::TELEMETRY_STATUS => Some(Ok(fake.status.clone())),
        method::TELEMETRY_PREVIEW => Some(Ok(json!({"path": "/v1/metrics", "body": fake.body}))),
        method::TELEMETRY_TEST => Some(Ok(fake.tested.clone())),
        method::SETTINGS_GET if !fake.newer.is_null() => {
            let mut answer = json!(data.settings);
            add(&mut answer["telemetry"], &fake.newer);
            Some(Ok(answer))
        }
        // Everything else of a save is the fake's own business.
        method::SETTINGS_SAVE => {
            let sent = params.pointer("/settings/telemetry")?;
            let sent: TelemetrySettings = serde_json::from_value(sent.clone()).ok()?;
            let problem = endpoint_problem(&sent.endpoint)?;
            let stored = sent.endpoint == data.settings.telemetry.endpoint;
            (sent.on || !stored).then(|| Err((error_code::INVALID_PARAMS, problem.to_string())))
        }
        _ => None,
    }
}

fn add(to: &mut Value, from: &Value) {
    match (to.as_object_mut(), from.as_object()) {
        (Some(to), Some(from)) => {
            for (key, value) in from {
                add(to.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
        _ => *to = from.clone(),
    }
}
