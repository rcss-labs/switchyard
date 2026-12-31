//! The assignee filter of a Jira board: who is listed, what is shown and what is remembered.

use app_core::boards::*;
use app_core::testing::{enable_boards, sample_data};
use app_core::viewstate::ViewState;
use switchyard_proto::*;

fn board() -> BoardView {
    let mut data = sample_data();
    enable_boards(&mut data);
    data.boards.unwrap().views.remove(0)
}

fn person(id: &str, name: &str) -> AssigneeFilter {
    AssigneeFilter::Person {
        id: Some(id.into()),
        name: name.into(),
    }
}

fn labels(view: &BoardView, chosen: &AssigneeFilter) -> Vec<String> {
    assignee_options(view, chosen)
        .into_iter()
        .map(|o| o.label)
        .collect()
}

fn shown(view: &BoardView, chosen: &AssigneeFilter) -> Vec<String> {
    view.columns
        .iter()
        .flat_map(|c| filtered_tickets(view, c, chosen))
        .map(|t| t.key.clone())
        .collect()
}

fn give(view: &mut BoardView, column: usize, at: usize, id: Option<&str>, name: &str) {
    let ticket = &mut view.columns[column].tickets[at];
    ticket.assignee_id = id.map(str::to_string);
    ticket.assignee = Some(name.into());
}

#[test]
fn people_are_listed_after_the_fixed_choices_by_name_whatever_the_case() {
    let mut view = board();
    give(&mut view, 1, 0, Some("acc-al"), "al Lowercase");
    assert_eq!(
        labels(&view, &AssigneeFilter::Everyone),
        [
            "Everyone",
            "Assigned to me",
            "Unassigned",
            "al Lowercase",
            "Bo Example",
            "Sam Sample"
        ]
    );
}

#[test]
fn a_person_and_no_one_filter_the_columns() {
    let view = board();
    assert_eq!(
        shown(&view, &AssigneeFilter::Everyone),
        ["FIX-1", "FIX-2", "FIX-3"]
    );
    assert_eq!(shown(&view, &person("acc-bo", "Bo Example")), ["FIX-1"]);
    assert_eq!(shown(&view, &AssigneeFilter::Unassigned), ["FIX-3"]);
}

#[test]
fn two_people_with_one_name_are_each_listed_and_filtered_by_their_own_account() {
    let mut view = board();
    give(&mut view, 0, 1, Some("acc-bo2"), "Bo Example");
    let options = assignee_options(&view, &AssigneeFilter::Everyone);
    let bos: Vec<&AssigneeOption> = options.iter().filter(|o| o.label == "Bo Example").collect();
    assert_eq!(bos.len(), 2);
    assert_eq!(shown(&view, &bos[0].filter), ["FIX-1"]);
    assert_eq!(shown(&view, &bos[1].filter), ["FIX-2"]);
}

#[test]
fn without_account_ids_the_name_tells_people_apart() {
    let mut view = board();
    view.me = None;
    give(&mut view, 0, 0, None, "Bo Example");
    give(&mut view, 0, 1, None, "Bo Example");
    let options = assignee_options(&view, &AssigneeFilter::Everyone);
    let names: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(names, ["Everyone", "Unassigned", "Bo Example"]);
    assert_eq!(shown(&view, &options[2].filter), ["FIX-1", "FIX-2"]);
}

#[test]
fn assigned_to_me_needs_me_and_means_everyone_while_me_is_absent() {
    let mut view = board();
    let mine = AssigneeFilter::Mine;
    assert_eq!(shown(&view, &mine), ["FIX-2"]);
    let options = assignee_options(&view, &mine);
    assert_eq!(
        options[selected_option(&view, &options, &mine)].label,
        "Assigned to me"
    );

    view.me = None;
    let options = assignee_options(&view, &mine);
    assert!(!options.iter().any(|o| o.filter == mine));
    assert_eq!(selected_option(&view, &options, &mine), 0);
    assert_eq!(shown(&view, &mine), ["FIX-1", "FIX-2", "FIX-3"]);
    assert_eq!(shown_words(&view, &mine), None);
}

#[test]
fn a_chosen_person_without_a_ticket_stays_listed_and_chosen() {
    let view = board();
    let gone = person("acc-gone", "Cy Gone");
    let options = assignee_options(&view, &gone);
    let at = selected_option(&view, &options, &gone);
    assert_eq!(options[at].label, "Cy Gone");
    assert!(shown(&view, &gone).is_empty());
    assert_eq!(
        shown_words(&view, &gone).as_deref(),
        Some("Showing 0 of 3 tickets")
    );
}

#[test]
fn the_count_is_of_the_columns_and_is_said_only_while_filtering() {
    let mut view = board();
    let bo = person("acc-bo", "Bo Example");
    assert_eq!(shown_words(&view, &AssigneeFilter::Everyone), None);
    assert_eq!(
        shown_words(&view, &bo).as_deref(),
        Some("Showing 1 of 3 tickets")
    );
    view.sends.push(BoardSend {
        key: "FIX-2".into(),
        title: "Rotate keys".into(),
        step: SendStep::Move,
        state: SendState::Running,
        problem: None,
        session_id: None,
        suggestion: None,
    });
    assert_eq!(
        shown_words(&view, &bo).as_deref(),
        Some("Showing 1 of 2 tickets")
    );
    assert_eq!(waiting(&view).count(), 1, "sends are not filtered");
}

#[test]
fn a_name_from_outside_is_one_line_and_not_endless() {
    let mut view = board();
    give(
        &mut view,
        0,
        0,
        Some("acc-bo"),
        &format!("A\n{}", "a".repeat(500)),
    );
    let options = assignee_options(&view, &AssigneeFilter::Everyone);
    let long = &options[3].label;
    assert!(
        long.starts_with("A a") && long.chars().count() <= 101,
        "{long}"
    );
}

#[test]
fn the_accessible_name_says_the_choice() {
    assert_eq!(assignee_spoken("Unassigned"), "Assignee: Unassigned");
}

#[test]
fn the_choice_is_kept_for_each_board_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view.json");
    let mut state = ViewState::default();
    state.set_board_assignee(1, person("acc-bo", "Bo Example"));
    state.set_board_assignee(2, AssigneeFilter::Mine);
    state.set_board_assignee(3, AssigneeFilter::Unassigned);
    state.set_board_assignee(3, AssigneeFilter::Everyone);
    state.save(&path).unwrap();
    let loaded = ViewState::load(&path);
    assert_eq!(loaded.board_assignee(1), person("acc-bo", "Bo Example"));
    assert_eq!(loaded.board_assignee(2), AssigneeFilter::Mine);
    assert_eq!(loaded.board_assignee(3), AssigneeFilter::Everyone);
    assert!(!loaded.board_assignees.contains_key(&3));
}

#[test]
fn one_unknown_choice_does_not_reset_the_view() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view.json");
    std::fs::write(
        &path,
        r#"{"window_width": 900,
            "board_assignees": {"1": {"kind": "from_the_future"}, "2": {"kind": "unassigned"}}}"#,
    )
    .unwrap();
    let loaded = ViewState::load(&path);
    assert_eq!(loaded.window_width, Some(900));
    assert_eq!(loaded.board_assignee(1), AssigneeFilter::Everyone);
    assert_eq!(loaded.board_assignee(2), AssigneeFilter::Unassigned);
}
