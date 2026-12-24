//! Two agents, one file (docs/api.md, "Collisions"): what a card says. Nothing is held back; only
//! words the owner sends reach an agent. Paths, branches and patches are plain text. No GTK.

use crate::pulls::cut;
use crate::state::AppState;
use switchyard_proto::*;

/// Paths, branches and addresses are cut at this many characters.
const LINE: usize = 300;
/// Ranges of one side that are named.
const RANGES: usize = 8;

pub fn supported(state: &AppState) -> bool {
    state
        .capabilities
        .iter()
        .any(|c| c == CAPABILITY_COLLISIONS)
}

/// The cards that say something now; what was made quiet, and generated files, are only in the panel.
pub fn loud(state: &AppState) -> Vec<&Collision> {
    if !supported(state) {
        return vec![];
    }
    state
        .collisions
        .iter()
        .filter(|card| !card.quiet && !card.generated)
        .collect()
}

pub fn cards_of<'a>(state: &'a AppState, session: &str) -> Vec<&'a Collision> {
    loud(state)
        .into_iter()
        .filter(|card| card.sides.iter().any(|side| side.session_id == session))
        .collect()
}

pub fn headline(card: &Collision) -> String {
    let agents = match card.sides.len() {
        2 => "two".to_string(),
        3 => "three".to_string(),
        n => n.to_string(),
    };
    format!("{} is changed by {agents} agents", cut(&card.path, LINE))
}

pub fn verdict(card: &Collision) -> &'static str {
    match card.lines {
        CollisionLines::Collide => "They will collide when the second one is merged.",
        CollisionLines::Apart => "Different places of the file: git can merge them.",
        CollisionLines::Unknown => "The lines could not be compared.",
    }
}

/// "Lines 40 to 62", "Line 3", "The whole file".
pub fn lines(side: &CollisionSide) -> String {
    if side.whole || side.ranges.is_empty() {
        return "The whole file".into();
    }
    let parts: Vec<String> = side
        .ranges
        .iter()
        .take(RANGES)
        .map(|[from, to]| {
            if from == to {
                format!("line {from}")
            } else {
                format!("lines {from} to {to}")
            }
        })
        .collect();
    let mut text = parts.join(", ");
    if side.ranges.len() > RANGES {
        text.push_str(", and more");
    }
    text[..1].make_ascii_uppercase();
    text
}

pub fn state_word(side: &CollisionSide) -> &'static str {
    if side.pull_url.is_some() {
        return "Pull request open";
    }
    match side.state {
        SessionState::Running => "Running",
        SessionState::WaitingOnMe => "Waiting for you",
        SessionState::Done => "Done",
        SessionState::Failed => "Failed",
        SessionState::Preparing => "Starting",
        SessionState::Review => "In review",
    }
}

/// What "Tell the second one" starts with; the owner changes it as wanted.
pub fn words_for_the_second(card: &Collision) -> String {
    let path = cut(&card.path, LINE);
    let mut words: Vec<String> = card
        .sides
        .iter()
        .filter(|side| side.session_id != card.second)
        .map(|side| {
            let pull = side.pull_url.as_ref().map_or(String::new(), |url| {
                format!(", pull request {}", cut(url, LINE))
            });
            let at = lines(side);
            let at = format!("{}{}", at[..1].to_ascii_lowercase(), &at[1..]);
            format!(
                "Another agent, \"{}\" (branch {}{pull}), also changes {path}, {at}.",
                cut(&side.name, 100),
                cut(&side.branch, LINE),
            )
        })
        .collect();
    words.push(
        "Keep your change of this file clear of those lines, or tell me how the two fit together."
            .into(),
    );
    words.join(" ")
}

/// The place of words for the second agent of a card. It names the agent: when Core changes who is
/// second, what was typed for the one does not go to the other.
pub fn tell_key(card: &str, second: &str) -> String {
    format!("collision:{card}:{second}")
}

/// The card and the agent of such a key.
pub fn of_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix("collision:")?.rsplit_once(':')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_collision;

    #[test]
    fn a_card_says_who_changed_what() {
        let mut card = sample_collision("c1", "src/client.rs", "a", "b");
        assert_eq!(headline(&card), "src/client.rs is changed by two agents");
        assert_eq!(
            verdict(&card),
            "They will collide when the second one is merged."
        );
        assert_eq!(lines(&card.sides[0]), "Lines 40 to 62");
        assert_eq!(state_word(&card.sides[0]), "Pull request open");
        card.sides[1].ranges = vec![[3, 3], [8, 9]];
        assert_eq!(lines(&card.sides[1]), "Line 3, lines 8 to 9");
        card.sides[1].whole = true;
        assert_eq!(lines(&card.sides[1]), "The whole file");
        card.lines = CollisionLines::Apart;
        assert_eq!(
            verdict(&card),
            "Different places of the file: git can merge them."
        );
        let words = words_for_the_second(&card);
        assert!(words.starts_with("Another agent, \""), "{words}");
        assert!(
            words.contains("branch ") && words.contains("pull request https://"),
            "{words}"
        );
        assert!(words.contains("src/client.rs, lines 40 to 62."), "{words}");
    }

    #[test]
    fn quiet_and_generated_files_say_nothing_and_an_older_core_nothing() {
        let mut state = AppState::default();
        let mut quiet = sample_collision("c2", "a.rs", "a", "b");
        quiet.quiet = true;
        let mut lock = sample_collision("c3", "Cargo.lock", "a", "b");
        lock.generated = true;
        state.collisions = vec![sample_collision("c1", "b.rs", "a", "b"), quiet, lock];
        assert!(loud(&state).is_empty());
        state.capabilities = vec![CAPABILITY_COLLISIONS.into()];
        assert_eq!(loud(&state).len(), 1);
        assert_eq!(cards_of(&state, "b")[0].id, "c1");
        assert!(cards_of(&state, "z").is_empty());
        assert_eq!(of_key(&tell_key("c:1", "ag-b")), Some(("c:1", "ag-b")));
    }
}
