use chrono::NaiveDate;
use std::collections::BTreeMap;
use switchyard_proto::TokenUsage;
use switchyard_store::{Store, UsageOfModel};

fn usage(input: u64, cost: f64) -> TokenUsage {
    TokenUsage {
        input_tokens: input,
        output_tokens: input * 2,
        cache_read_tokens: input * 3,
        cache_write_tokens: input * 4,
        estimated_cost_usd: cost,
        unpriced_models: Vec::new(),
    }
}

fn row(session: &str, model: &str, input: u64, cost: f64) -> UsageOfModel {
    UsageOfModel {
        session_id: session.into(),
        model: model.into(),
        usage: usage(input, cost),
    }
}

#[test]
fn usage_is_summed_over_days_by_agent_and_model() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("yard.db")).unwrap();
    let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
    let models = |list: &[(&str, TokenUsage)]| -> BTreeMap<String, TokenUsage> {
        list.iter()
            .map(|(model, usage)| (model.to_string(), usage.clone()))
            .collect()
    };
    let total = usage(100, 100.0);
    store
        .set_usage_day(
            "s1",
            day(1),
            &total,
            &models(&[("opus", usage(1, 0.5)), ("haiku", usage(2, 0.25))]),
        )
        .unwrap();
    store
        .set_usage_day("s1", day(2), &total, &models(&[("opus", usage(10, 1.0))]))
        .unwrap();
    // A day recorded without models counts for the unknown model.
    store.set_usage_total("s1", day(3), &usage(5, 2.0)).unwrap();
    store
        .set_usage_day("s2", day(1), &total, &models(&[("opus", usage(7, 0.5))]))
        .unwrap();

    assert_eq!(
        store.usage_by_agent_and_model().unwrap(),
        [
            row("s1", "<unknown>", 5, 2.0),
            row("s1", "haiku", 2, 0.25),
            row("s1", "opus", 11, 1.5),
            row("s2", "opus", 7, 0.5),
        ]
    );
}
