//! `sessions.tell`, `sessions.circles*`, `collisions.*`, `limits.get` and `terminals.typed` of the
//! fake Core, over invented agents.

use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use switchyard_proto::*;

#[derive(Debug, Default)]
pub struct FakeWatch {
    pub tries: Vec<CircleTry>,
    pub collisions: Vec<Collision>,
    pub notes: Vec<String>,
    pub diffs: HashMap<String, CollisionDiff>,
    pub limits: Limits,
    /// What the next `sessions.tell` is refused with.
    pub tell_refused: Option<String>,
    /// `sessions.circles_quiet` fails.
    pub refuse_quiet: bool,
}

pub fn sample_collision(id: &str, path: &str, first: &str, second: &str) -> Collision {
    let side = |session: &str, name: &str, ranges, pull: Option<&str>| CollisionSide {
        session_id: session.into(),
        name: name.into(),
        state: SessionState::Running,
        branch: format!("switchyard/{session}"),
        ranges,
        whole: false,
        pull_url: pull.map(Into::into),
    };
    Collision {
        id: id.into(),
        project: "shop-api".into(),
        host: None,
        path: path.into(),
        lines: CollisionLines::Collide,
        sides: vec![
            side(
                first,
                "Tag untagged volumes",
                vec![[40, 62]],
                Some("https://github.com/acme/shop-api/pull/415"),
            ),
            side(second, "Review retry logic", vec![[55, 71]], None),
        ],
        second: second.into(),
        found_at: Utc::now(),
        quiet: false,
        generated: false,
        notes: vec![],
    }
}

impl FakeWatch {
    /// Two cards, one of a lock file, the tries of a failing test, and limits.
    pub fn sample(first: &str, second: &str) -> FakeWatch {
        let now = Utc::now();
        let collision = sample_collision("c1", "src/client.rs", first, second);
        let mut lock = sample_collision("c2", "Cargo.lock", first, second);
        lock.generated = true;
        let patch = |session: &str, patch: &str, cut| CollisionPatch {
            session_id: session.into(),
            patch: patch.into(),
            cut,
        };
        let diff = CollisionDiff {
            path: collision.path.clone(),
            sides: vec![
                patch(first, "@@ -40,4 +40,5 @@\n fn send(&self, part: Part) {\n-    self.post(part)\n+    self.tag(&part);\n+    self.post(part)\n }\n", false),
                patch(second, "@@ -55,3 +55,6 @@\n-    self.post(part)\n+    for wait in BACKOFF {\n+        if self.post(part).is_ok() { return }\n+        sleep(wait);\n+    }\n", true),
            ],
        };
        let window =
            |id, minutes, used, resets: Duration, outlook, full: Option<Duration>| LimitWindow {
                id,
                minutes,
                used_percent: Some(used),
                resets_at: Some(now + resets),
                as_of: now - Duration::minutes(8),
                full_at: full.map(|f| now + f),
                outlook,
                reached: false,
            };
        let tool = |agent, host: Option<&str>, windows: Vec<LimitWindow>| ToolLimits {
            agent,
            host: host.map(Into::into),
            plan: None,
            source: if windows.is_empty() {
                LimitSource::None
            } else {
                LimitSource::Log
            },
            problem: None,
            credits: (agent == AgentKind::Codex).then_some(false),
            continues_itself: agent == AgentKind::Claude,
            windows,
        };
        use LimitOutlook::{Enough, FullBeforeReset};
        use LimitWindowId::{FiveHours, Week};
        FakeWatch {
            tries: (0..6)
                .map(|n| CircleTry {
                    at: now - Duration::minutes(24 - n * 4),
                    command: "cargo test upload".into(),
                    error: "test upload::retry ... FAILED: port 8080 already in use".into(),
                    changed_before: (n > 0).then_some(n < 4),
                })
                .collect(),
            collisions: vec![collision, lock],
            notes: vec!["DO-4501 is on a computer whose Switchyard cannot compare files.".into()],
            diffs: HashMap::from([("c1".to_string(), diff)]),
            limits: Limits {
                tools: vec![
                    tool(
                        AgentKind::Claude,
                        None,
                        vec![
                            window(
                                FiveHours,
                                300,
                                78.0,
                                Duration::hours(2),
                                FullBeforeReset,
                                Some(Duration::minutes(40)),
                            ),
                            window(Week, 10080, 46.0, Duration::days(3), Enough, None),
                        ],
                    ),
                    tool(
                        AgentKind::Codex,
                        None,
                        vec![window(
                            FiveHours,
                            300,
                            21.0,
                            Duration::hours(3),
                            Enough,
                            None,
                        )],
                    ),
                    // A stop on a computer where no window is known.
                    tool(
                        AgentKind::Claude,
                        Some("studio"),
                        vec![LimitWindow {
                            id: LimitWindowId::Other,
                            minutes: 0,
                            used_percent: None,
                            resets_at: None,
                            as_of: now,
                            full_at: None,
                            outlook: LimitOutlook::Unknown,
                            reached: true,
                        }],
                    ),
                ],
                waiting: vec![LimitWait {
                    session_id: first.into(),
                    continues_at: Some(now + Duration::hours(2)),
                }],
                suggested_agent: Some(AgentKind::Codex),
            },
            tell_refused: None,
            refuse_quiet: false,
        }
    }

    pub(super) fn answer(
        &mut self,
        method_name: &str,
        params: &Value,
        sessions: &mut [Session],
        events: &mut Vec<Event>,
    ) -> Result<Value, (i64, String)> {
        let gone = || (error_code::NOT_FOUND, "no such card".to_string());
        match method_name {
            method::SESSIONS_TELL => match self.tell_refused.take() {
                Some(why) => Err((error_code::CONFLICT, why)),
                None => Ok(json!({"type": [{"paste": params["text"]}, {"key": "enter"}]})),
            },
            method::SESSIONS_CIRCLES => Ok(json!({"tries": self.tries})),
            method::SESSIONS_CIRCLES_QUIET => {
                if self.refuse_quiet {
                    return Err(gone());
                }
                let session = sessions
                    .iter_mut()
                    .find(|s| params["id"] == s.id.as_str())
                    .ok_or_else(gone)?;
                session.circles_quiet = params["quiet"].as_bool().unwrap_or_default();
                events.push(Event::SessionChanged(session.clone()));
                Ok(json!(session))
            }
            method::COLLISIONS_LIST => Ok(json!(self.collisions)),
            method::COLLISIONS_NOTES => Ok(json!(self.notes)),
            method::COLLISIONS_DIFF => params["id"]
                .as_str()
                .and_then(|id| self.diffs.get(id))
                .map(|d| json!(d))
                .ok_or_else(gone),
            method::COLLISIONS_QUIET => {
                let card = self
                    .collisions
                    .iter_mut()
                    .find(|c| params["id"] == c.id.as_str())
                    .ok_or_else(gone)?;
                card.quiet = params["scope"] != "undo";
                events.push(Event::CollisionsChanged {});
                Ok(json!(self.collisions))
            }
            method::LIMITS_GET => Ok(json!(self.limits)),
            method::TERMINALS_TYPED => Ok(json!({})),
            _ => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        }
    }
}
