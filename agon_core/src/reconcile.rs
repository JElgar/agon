//! Finds what two scorers both recorded before either saw the other's, so a
//! goal one of them has uploaded isn't counted again for the other.

use chrono::TimeDelta;
use serde::{Deserialize, Serialize};

use crate::badminton::Badminton;
use crate::cricket::Cricket;
use crate::fold::{FoldInput, Timed};
use crate::football::Football;
use crate::netball::Netball;
use crate::padel::Padel;
use crate::sport::{Overlap, Sport};
use crate::squash::Squash;
use crate::table_tennis::TableTennis;
use crate::tennis::Tennis;

/// One moment both scorers recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi))]
pub struct Overlapping {
    /// The event's index in `ours`.
    pub ours: usize,
    /// The event's index in `theirs`.
    pub theirs: usize,
    /// Whether they recorded the same thing. If not, such as a point given to
    /// different sides, there is no telling who is right.
    pub same: bool,
}

/// The moments recorded in both `ours` and `theirs`, two logs of one match
/// that were kept apart. Each event is in at most one of them. Only the
/// inputs' events are read.
pub fn reconcile(ours: &FoldInput, theirs: &FoldInput) -> Vec<Overlapping> {
    use FoldInput as I;
    match (ours, theirs) {
        (I::Football { events: a, .. }, I::Football { events: b, .. }) => pair::<Football>(a, b),
        (I::Cricket { events: a, .. }, I::Cricket { events: b, .. }) => pair::<Cricket>(a, b),
        (I::Netball { events: a, .. }, I::Netball { events: b, .. }) => pair::<Netball>(a, b),
        (I::Tennis { events: a, .. }, I::Tennis { events: b, .. }) => pair::<Tennis>(a, b),
        (I::Padel { events: a, .. }, I::Padel { events: b, .. }) => pair::<Padel>(a, b),
        (I::Badminton { events: a, .. }, I::Badminton { events: b, .. }) => pair::<Badminton>(a, b),
        (I::Squash { events: a, .. }, I::Squash { events: b, .. }) => pair::<Squash>(a, b),
        (I::TableTennis { events: a, .. }, I::TableTennis { events: b, .. }) => {
            pair::<TableTennis>(a, b)
        }
        // Two different sports.
        (
            I::Football { .. }
            | I::Cricket { .. }
            | I::Netball { .. }
            | I::Tennis { .. }
            | I::Padel { .. }
            | I::Badminton { .. }
            | I::Squash { .. }
            | I::TableTennis { .. },
            _,
        ) => Vec::new(),
    }
}

/// Pairs each of our events with the nearest of theirs. What both recorded
/// alike is paired first, so a disagreement is only what is left over.
fn pair<S: Sport>(
    ours: &[Timed<S::LiveEvent>],
    theirs: &[Timed<S::LiveEvent>],
) -> Vec<Overlapping> {
    let mut found: Vec<Overlapping> = Vec::new();
    for wanted in [Overlap::Same, Overlap::Differs] {
        for (i, a) in ours.iter().enumerate() {
            if found.iter().any(|f| f.ours == i) {
                continue;
            }
            let nearest = theirs
                .iter()
                .enumerate()
                .filter(|(j, _)| !found.iter().any(|f| f.theirs == *j))
                .filter_map(|(j, b)| {
                    let apart: TimeDelta = (a.occurred_at - b.occurred_at).abs();
                    (S::overlap(&a.event, &b.event, apart) == Some(wanted)).then_some((apart, j))
                })
                .min();
            if let Some((_, theirs)) = nearest {
                found.push(Overlapping {
                    ours: i,
                    theirs,
                    same: wanted == Overlap::Same,
                });
            }
        }
    }
    found.sort_by_key(|f| f.ours);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A log of `(seconds, event JSON)`.
    fn log(sport: &str, events: &[(u32, &str)]) -> FoldInput {
        let events: Vec<_> = events
            .iter()
            .map(|(at, event)| {
                format!(
                    r#"{{"occurred_at":"2026-01-01T10:{:02}:{:02}Z","event":{event}}}"#,
                    at / 60,
                    at % 60
                )
            })
            .collect();
        let json = format!(r#"{{"sport":"{sport}","events":[{}]}}"#, events.join(","));
        serde_json::from_str(&json).unwrap()
    }

    /// `(ours, theirs, same)` for each pair.
    fn pairs(sport: &str, a: &[(u32, &str)], b: &[(u32, &str)]) -> Vec<(usize, usize, bool)> {
        reconcile(&log(sport, a), &log(sport, b))
            .into_iter()
            .map(|p| (p.ours, p.theirs, p.same))
            .collect()
    }

    const GOAL_A: &str = r#"{"kind":"Goal","side_id":"a","own_goal":false,"penalty":false}"#;
    const GOAL_A_NAMED: &str =
        r#"{"kind":"Goal","side_id":"a","scorer_player_id":"p","own_goal":false,"penalty":false}"#;
    const GOAL_B: &str = r#"{"kind":"Goal","side_id":"b","own_goal":false,"penalty":false}"#;
    const HALF_TIME: &str = r#"{"kind":"Period","period":"half_time"}"#;
    const FULL_TIME: &str = r#"{"kind":"Period","period":"full_time"}"#;
    const POINT_A: &str = r#"{"kind":"Point","side_id":"a","server_side_id":"a"}"#;
    const POINT_B: &str = r#"{"kind":"Point","side_id":"b","server_side_id":"a"}"#;

    #[test]
    fn one_goal_recorded_twice_is_the_same_whoever_names_the_scorer() {
        let found = pairs("football", &[(0, GOAL_A)], &[(60, GOAL_A_NAMED)]);
        assert_eq!(found, [(0, 0, true)]);
    }

    #[test]
    fn goals_minutes_apart_are_separate() {
        assert!(pairs("football", &[(0, GOAL_A)], &[(300, GOAL_A)]).is_empty());
        assert!(pairs("football", &[(0, GOAL_A)], &[(60, GOAL_B)]).is_empty());
    }

    #[test]
    fn each_event_pairs_once() {
        let found = pairs("football", &[(10, GOAL_A)], &[(0, GOAL_A), (12, GOAL_A)]);
        assert_eq!(found, [(0, 1, true)]);
        let found = pairs("football", &[(0, GOAL_A), (12, GOAL_A)], &[(10, GOAL_A)]);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn a_period_marker_pairs_however_late() {
        let found = pairs(
            "football",
            &[(0, HALF_TIME), (900, FULL_TIME)],
            &[(400, HALF_TIME)],
        );
        assert_eq!(found, [(0, 0, true)]);
    }

    #[test]
    fn a_run_of_points_pairs_in_step() {
        for sport in ["tennis", "padel", "badminton", "squash", "table_tennis"] {
            let ours = [(0, POINT_A), (12, POINT_A), (24, POINT_B), (36, POINT_A)];
            let theirs = [(2, POINT_A), (13, POINT_A), (27, POINT_B)];
            assert_eq!(
                pairs(sport, &ours, &theirs),
                [(0, 0, true), (1, 1, true), (2, 2, true)],
                "{sport}"
            );
        }
    }

    #[test]
    fn a_point_given_to_different_sides_is_a_disagreement() {
        assert_eq!(
            pairs("squash", &[(0, POINT_A)], &[(1, POINT_B)]),
            [(0, 0, false)]
        );
        // The matching point is found before the nearer one that differs.
        assert_eq!(
            pairs("squash", &[(3, POINT_A)], &[(4, POINT_B), (8, POINT_A)]),
            [(0, 1, true)]
        );
    }

    #[test]
    fn a_fault_and_the_point_after_it_are_separate() {
        let fault = r#"{"kind":"Fault","side_id":"a"}"#;
        let point = r#"{"kind":"Point","side_id":"a"}"#;
        for sport in ["tennis", "padel"] {
            assert!(pairs(sport, &[(0, fault)], &[(4, point)]).is_empty());
            assert_eq!(
                pairs(sport, &[(0, fault), (5, point)], &[(1, fault), (6, point)]),
                [(0, 0, true), (1, 1, true)]
            );
        }
    }

    #[test]
    fn a_ball_is_told_apart_by_its_number_and_time() {
        let ball = |n: u32, runs: u32| {
            format!(
                r#"{{"kind":"Delivery","over":0,"ball":{n},"bowler_player_id":"p","striker_player_id":"s","non_striker_player_id":"n","runs_off_bat":{runs}}}"#
            )
        };
        let (one, two, one_for_four) = (ball(1, 1), ball(2, 1), ball(1, 4));
        assert_eq!(pairs("cricket", &[(0, &one)], &[(3, &one)]), [(0, 0, true)]);
        assert!(pairs("cricket", &[(0, &one)], &[(3, &two)]).is_empty());
        assert!(pairs("cricket", &[(0, &one)], &[(40, &one)]).is_empty());
        assert_eq!(
            pairs("cricket", &[(0, &one)], &[(3, &one_for_four)]),
            [(0, 0, false)]
        );
    }

    #[test]
    fn netball_goals_pair_only_when_seconds_apart() {
        let goal = r#"{"kind":"Goal","side_id":"a","two_points":false}"#;
        assert_eq!(pairs("netball", &[(0, goal)], &[(6, goal)]), [(0, 0, true)]);
        assert!(pairs("netball", &[(0, goal)], &[(20, goal)]).is_empty());
    }

    #[test]
    fn different_sports_never_overlap() {
        let ours = log("squash", &[(0, POINT_A)]);
        assert!(reconcile(&ours, &log("badminton", &[(0, POINT_A)])).is_empty());
    }
}
