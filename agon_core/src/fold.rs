//! One entry point that folds an event log for any sport, so a client holds a
//! single call rather than one per sport. Adding a sport adds a variant to
//! each enum here.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::cricket::{self, Cricket};
use crate::football::{self, Football};
use crate::netball::{self, Netball};
use crate::sport::Sport;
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
}

/// Folds `input`'s events into a score. `side_ids` are the match's own sides,
/// used to decide the winner.
pub fn fold(input: FoldInput, side_ids: &[String]) -> FoldOutput {
    match input {
        FoldInput::Football { events, format } => {
            let events: Vec<_> = events
                .into_iter()
                .map(|t| (t.occurred_at, t.event))
                .collect();
            let score = Football::from_events(&events, format.as_ref());
            let winner = Football::winner(&score, side_ids);
            FoldOutput::Football { score, winner }
        }
        FoldInput::Cricket { events, format } => {
            let events: Vec<_> = events
                .into_iter()
                .map(|t| (t.occurred_at, t.event))
                .collect();
            let score = Cricket::from_events(&events, format.as_ref());
            let winner = Cricket::winner(&score, side_ids);
            FoldOutput::Cricket { score, winner }
        }
        FoldInput::Netball { events, format } => {
            let events: Vec<_> = events
                .into_iter()
                .map(|t| (t.occurred_at, t.event))
                .collect();
            let score = Netball::from_events(&events, format.as_ref());
            let winner = Netball::winner(&score, side_ids);
            FoldOutput::Netball { score, winner }
        }
        FoldInput::Tennis { events, format } => {
            let events: Vec<_> = events
                .into_iter()
                .map(|t| (t.occurred_at, t.event))
                .collect();
            let score = Tennis::from_events(&events, format.as_ref());
            let winner = Tennis::winner(&score, side_ids);
            FoldOutput::Tennis { score, winner }
        }
    }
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
