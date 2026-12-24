//! An agent that seems to go in circles (docs/api.md, "Circles"): what its bar says. Core sends
//! numbers; the sentence is made here. Nothing here stops or changes an agent. No GTK.

use crate::state::AppState;
use chrono::{DateTime, Utc};
use switchyard_proto::*;

/// What the bar and the row of this agent show; None when there is nothing to say.
pub fn shown<'a>(state: &AppState, session: &'a Session) -> Option<&'a Circles> {
    let working = matches!(
        session.state,
        SessionState::Running | SessionState::WaitingOnMe
    );
    let told = state.capabilities.iter().any(|c| c == CAPABILITY_CIRCLES);
    session
        .circles
        .as_ref()
        .filter(|_| told && working && !session.circles_quiet)
}

pub fn headline(circles: &Circles, now: DateTime<Utc>) -> String {
    let minutes = minutes(circles, now);
    let long = match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m} min"),
    };
    format!("This agent seems to go in circles for {long}")
}

pub fn sentence(circles: &Circles, now: DateTime<Utc>) -> String {
    match circles.kind {
        CircleKind::SameError => {
            let mut text = format!(
                "The same command failed {} times with the same error.",
                circles.tries
            );
            if let Some(after) = circles.changed_after_try {
                text.push_str(&format!(
                    " Nothing in the code changed since the {} try.",
                    ordinal(after)
                ));
            }
            text
        }
        CircleKind::NoChange => {
            let worked = minutes(circles, now);
            let steps = circles
                .calls
                .map_or(String::new(), |calls| format!(" and {calls} steps"));
            format!("It has worked for {worked} minutes{steps}, and no file changed.")
        }
    }
}

fn minutes(circles: &Circles, now: DateTime<Utc>) -> i64 {
    (now - circles.since).num_minutes().max(0)
}

fn ordinal(n: u32) -> String {
    const WORDS: [&str; 10] = [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth",
        "tenth",
    ];
    if let Some(word) = WORDS.get((n as usize).wrapping_sub(1)) {
        return word.to_string();
    }
    let end = match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{n}{end}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn circles(kind: CircleKind, minutes: i64, now: DateTime<Utc>) -> Circles {
        Circles {
            since: now - Duration::minutes(minutes),
            kind,
            tries: 6,
            calls: Some(55),
            sample: None,
            command: None,
            changed_after_try: Some(4),
        }
    }

    #[test]
    fn the_sentence_is_made_from_the_numbers() {
        let now = Utc::now();
        let same = circles(CircleKind::SameError, 24, now);
        assert_eq!(
            headline(&same, now),
            "This agent seems to go in circles for 24 min"
        );
        assert_eq!(
            sentence(&same, now),
            "The same command failed 6 times with the same error. Nothing in the code changed since the fourth try."
        );
        let long = circles(CircleKind::NoChange, 100, now);
        assert_eq!(
            headline(&long, now),
            "This agent seems to go in circles for 1 h 40 min"
        );
        assert_eq!(
            sentence(&long, now),
            "It has worked for 100 minutes and 55 steps, and no file changed."
        );
        let mut late = circles(CircleKind::SameError, 1, now);
        late.changed_after_try = Some(12);
        assert!(sentence(&late, now).ends_with("since the 12th try."));
        late.changed_after_try = None;
        assert!(sentence(&late, now).ends_with("with the same error."));
    }

    #[test]
    fn a_quiet_or_ended_agent_and_an_older_core_show_nothing() {
        let mut state = AppState::default();
        let mut s = crate::testing::sample_data().sessions.remove(0);
        s.state = SessionState::Running;
        s.circles = Some(circles(CircleKind::SameError, 24, Utc::now()));
        assert!(shown(&state, &s).is_none(), "an older Core");
        state.capabilities = vec![CAPABILITY_CIRCLES.into()];
        assert!(shown(&state, &s).is_some());
        s.circles_quiet = true;
        assert!(shown(&state, &s).is_none());
        s.circles_quiet = false;
        s.state = SessionState::Done;
        assert!(shown(&state, &s).is_none());
    }
}
