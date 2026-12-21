use switchyard_policies::*;
use switchyard_proto::*;
#[test]
fn probe() {
    let ctx = Context::new("/w".into(), None, balanced_profile());
    for c in [
        "curl https://unlisted.example/x",
        "brew install foo",
        "eval \"$(cat x)\"",
        "git push origin v1.0.0",
        "git tag v1 && git push --tags",
        "$FOO bar",
        "frobnicate | sh",
        "cat /etc/hosts",
        "git push origin feat/zz",
    ] {
        let check = HookCheck {
            session_id: "s".into(),
            tool_name: "Bash".into(),
            tool_input: serde_json::json!({"command": c}),
            cwd: None,
        };
        let v = evaluate(&check, &ctx, &Default::default(), &[]);
        let items = classify(&check, &ctx);
        eprintln!(
            "{c:40} => {:?} {:?} {:?}",
            v.mode,
            v.capability,
            items
                .iter()
                .map(|i| (i.floor, i.detail.clone()))
                .collect::<Vec<_>>()
        );
    }
}
