//! One entry point that folds an event log for any sport, so a client holds a
//! single call rather than one per sport. Adding a sport adds a variant to
//! each enum here.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::badminton::{self, Badminton};
use crate::cricket::{self, Cricket};
use crate::football::{self, Football};
use crate::netball::{self, Netball};
use crate::rally::RallyScore;
use crate::sport::Sport;
use crate::squash::{self, Squash};
use crate::table_tennis::{self, TableTennis};
use crate::tennis::{self, Tennis};

/// A live event with the device-clock time it was recorded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
pub struct Timed<E> {
    #[cfg_attr(feature = "wasm", tsify(type = "string"))]
    pub occurred_at: DateTime<Utc>,
    pub event: E,
}

/// An ordered event log to fold, tagged by sport.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(from_wasm_abi))]
#[serde(tag = "sport", rename_all = "snake_case")]
pub enum FoldInput {
    Football {
        events: Vec<Timed<football::LiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<football::Format>,
    },
    Cricket {
        events: Vec<Timed<cricket::CricketLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<cricket::CricketFormat>,
    },
    Netball {
        events: Vec<Timed<netball::NetballLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<netball::NetballFormat>,
    },
    Tennis {
        events: Vec<Timed<tennis::TennisLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<tennis::TennisFormat>,
    },
    Badminton {
        events: Vec<Timed<badminton::BadmintonLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<badminton::BadmintonFormat>,
    },
    Squash {
        events: Vec<Timed<squash::SquashLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<squash::SquashFormat>,
    },
    TableTennis {
        events: Vec<Timed<table_tennis::TableTennisLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<table_tennis::TableTennisFormat>,
    },
}

/// The folded score and its winner, tagged by sport.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi))]
#[serde(tag = "sport", rename_all = "snake_case")]
pub enum FoldOutput {
    Football {
        score: football::FootballScore,
        #[cfg_attr(feature = "wasm", tsify(optional))]
        winner: Option<String>,
    },
    Cricket {
        score: cricket::CricketScore,
        #[cfg_attr(feature = "wasm", tsify(optional))]
        winner: Option<String>,
    },
    Netball {
        score: netball::NetballScore,
        #[cfg_attr(feature = "wasm", tsify(optional))]
        winner: Option<String>,
    },
    Tennis {
        score: tennis::TennisScore,
        #[cfg_attr(feature = "wasm", tsify(optional))]
        winner: Option<String>,
    },
    Badminton {
        score: RallyScore,
        #[cfg_attr(feature = "wasm", tsify(optional))]
        winner: Option<String>,
    },
    Squash {
        score: RallyScore,
        #[cfg_attr(feature = "wasm", tsify(optional))]
        winner: Option<String>,
    },
    TableTennis {
        score: RallyScore,
        #[cfg_attr(feature = "wasm", tsify(optional))]
        winner: Option<String>,
    },
}

/// Folds `input`'s events into a score. `side_ids` are the match's own sides,
/// used to decide the winner.
pub fn fold(input: FoldInput, side_ids: &[String]) -> FoldOutput {
    match input {
        FoldInput::Football { events, format } => {
            let (score, winner) = fold_sport::<Football>(events, format, side_ids);
            FoldOutput::Football { score, winner }
        }
        FoldInput::Cricket { events, format } => {
            let (score, winner) = fold_sport::<Cricket>(events, format, side_ids);
            FoldOutput::Cricket { score, winner }
        }
        FoldInput::Netball { events, format } => {
            let (score, winner) = fold_sport::<Netball>(events, format, side_ids);
            FoldOutput::Netball { score, winner }
        }
        FoldInput::Tennis { events, format } => {
            let (score, winner) = fold_sport::<Tennis>(events, format, side_ids);
            FoldOutput::Tennis { score, winner }
        }
        FoldInput::Badminton { events, format } => {
            let (score, winner) = fold_sport::<Badminton>(events, format, side_ids);
            FoldOutput::Badminton { score, winner }
        }
        FoldInput::Squash { events, format } => {
            let (score, winner) = fold_sport::<Squash>(events, format, side_ids);
            FoldOutput::Squash { score, winner }
        }
        FoldInput::TableTennis { events, format } => {
            let (score, winner) = fold_sport::<TableTennis>(events, format, side_ids);
            FoldOutput::TableTennis { score, winner }
        }
    }
}

fn fold_sport<S: Sport>(
    events: Vec<Timed<S::LiveEvent>>,
    format: Option<S::Format>,
    side_ids: &[String],
) -> (S::Score, Option<String>) {
    let events: Vec<_> = events
        .into_iter()
        .map(|t| (t.occurred_at, t.event))
        .collect();
    let score = S::from_events(&events, format.as_ref());
    let winner = S::winner(&score, side_ids);
    (score, winner)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::football::{GoalEvent, LiveEvent};

    #[test]
    fn folds_a_football_log_and_names_the_winner() {
        let goal = |side: &str| Timed {
            occurred_at: Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
            event: LiveEvent::Goal(GoalEvent {
                side_id: side.into(),
                scorer_player_id: None,
                assist_player_id: None,
                own_goal: false,
                penalty: false,
                minute: None,
                occurred_at: None,
            }),
        };
        let out = fold(
            FoldInput::Football {
                events: vec![goal("a"), goal("a"), goal("b")],
                format: None,
            },
            &["a".to_string(), "b".to_string()],
        );
        let FoldOutput::Football { score, winner } = out else {
            panic!("expected football")
        };
        assert_eq!(score.score["a"], 2);
        assert_eq!(winner.as_deref(), Some("a"));
    }

    #[test]
    fn folds_a_cricket_innings() {
        let input: FoldInput = serde_json::from_str(
            r#"{"sport":"cricket","events":[
            {"occurred_at":"2023-11-14T22:13:20Z","event":{"kind":"InningsStart","batting_side_id":"a","bowling_side_id":"b"}},
            {"occurred_at":"2023-11-14T22:14:20Z","event":{"kind":"Delivery","over":0,"ball":1,
              "bowler_player_id":"p","striker_player_id":"s","non_striker_player_id":"n","runs_off_bat":4}}]}"#,
        )
        .unwrap();
        let FoldOutput::Cricket { score, winner } = fold(input, &["a".into(), "b".into()]) else {
            panic!("expected cricket")
        };
        assert_eq!(score.innings[0].runs, 4);
        assert_eq!(winner.as_deref(), Some("a"));
    }

    #[test]
    fn folds_netball_goals() {
        let input: FoldInput = serde_json::from_str(
            r#"{"sport":"netball","events":[
            {"occurred_at":"2023-11-14T22:13:20Z","event":{"kind":"Goal","side_id":"a","two_points":true}},
            {"occurred_at":"2023-11-14T22:14:20Z","event":{"kind":"Goal","side_id":"b","two_points":false}}]}"#,
        )
        .unwrap();
        let FoldOutput::Netball { score, winner } = fold(input, &["a".into(), "b".into()]) else {
            panic!("expected netball")
        };
        assert_eq!(score.score["a"], 2);
        assert_eq!(winner.as_deref(), Some("a"));
    }

    #[test]
    fn folds_tennis_points() {
        let point = |side: &str| {
            format!(
                r#"{{"occurred_at":"2023-11-14T22:13:20Z","event":{{"kind":"Point","side_id":"{side}"}}}}"#
            )
        };
        let events = ["a", "a", "a", "a"].map(point).join(",");
        let input: FoldInput = serde_json::from_str(&format!(
            r#"{{"sport":"tennis","events":[{events}],"format":{{"sets_to_win":2,"games_per_set":6,
            "no_ad":false,"tiebreak_points":7,"final_set_match_tiebreak":false,"match_tiebreak_points":10}}}}"#
        ))
        .unwrap();
        let FoldOutput::Tennis { score, winner } = fold(input, &["a".into(), "b".into()]) else {
            panic!("expected tennis")
        };
        assert_eq!(score.sets["a"], vec![1]);
        assert_eq!(winner, None);
    }

    /// Each rally sport's default rules, by playing one game to its target.
    #[test]
    fn folds_rally_sports_with_their_own_defaults() {
        for (sport, points) in [("badminton", 21), ("squash", 11), ("table_tennis", 11)] {
            let play = |n: usize| {
                let point = r#"{"occurred_at":"2023-11-14T22:13:20Z","event":{"kind":"Point","side_id":"a",
                    "serve":{"serving_side_id":"a","receiving_side_id":"b"}}}"#;
                let events = vec![point; n].join(",");
                let input: FoldInput =
                    serde_json::from_str(&format!(r#"{{"sport":"{sport}","events":[{events}]}}"#))
                        .unwrap();
                match fold(input, &["a".into(), "b".into()]) {
                    FoldOutput::Badminton { score, .. }
                    | FoldOutput::Squash { score, .. }
                    | FoldOutput::TableTennis { score, .. } => score,
                    other => panic!("unexpected {other:?}"),
                }
            };
            assert_eq!(play(points - 1).games_finished(), 0, "{sport}");
            let won = play(points);
            assert_eq!(won.games_won()["a"], 1, "{sport}");
            assert!(won.next_serve.is_some(), "{sport}");
        }
    }

    #[test]
    fn badminton_stops_at_thirty() {
        let point = |side: &str| Timed {
            occurred_at: Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
            event: badminton::BadmintonLiveEvent::Point(crate::rally::RallyPointEvent {
                side_id: side.into(),
                serve: crate::rally::Serve {
                    serving_side_id: "a".into(),
                    receiving_side_id: "b".into(),
                },
                player_id: None,
            }),
        };
        let mut events: Vec<_> = ["a", "b"].repeat(29).into_iter().map(point).collect();
        events.push(point("b"));
        let input = FoldInput::Badminton {
            events,
            format: None,
        };
        let FoldOutput::Badminton { score, .. } = fold(input, &[]) else {
            panic!("expected badminton")
        };
        assert_eq!((score.games["a"][0], score.games["b"][0]), (29, 30));
        assert_eq!(score.games_won()["b"], 1);
    }

    #[test]
    fn input_uses_the_api_event_shape() {
        let input: FoldInput = serde_json::from_str(
            r#"{"sport":"football","events":[{"occurred_at":"2023-11-14T22:13:20Z",
            "event":{"kind":"Period","period":"kick_off"}}]}"#,
        )
        .unwrap();
        let FoldInput::Football { events, .. } = input else {
            panic!("expected football")
        };
        assert_eq!(events.len(), 1);
    }
}
