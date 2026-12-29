//! One entry point that folds an event log for any sport, so a client holds a
//! single call rather than one per sport. Adding a sport adds a variant to
//! each enum here.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::badminton::{self, Badminton};
use crate::cricket::{self, Cricket};
use crate::football::{self, Football};
use crate::netball::{self, Netball};
use crate::padel::{self, Padel};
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

/// Ordered events to fold, tagged by sport. With a `score`, folding carries on
/// from it, so a client that has a score and some newer events doesn't need
/// the whole log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(from_wasm_abi))]
#[serde(tag = "sport", rename_all = "snake_case")]
pub enum FoldInput {
    Football {
        events: Vec<Timed<football::LiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        score: Option<football::FootballScore>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<football::Format>,
    },
    Cricket {
        events: Vec<Timed<cricket::CricketLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        score: Option<cricket::CricketScore>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<cricket::CricketFormat>,
    },
    Netball {
        events: Vec<Timed<netball::NetballLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        score: Option<netball::NetballScore>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<netball::NetballFormat>,
    },
    Tennis {
        events: Vec<Timed<tennis::TennisLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        score: Option<tennis::TennisScore>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<tennis::TennisFormat>,
    },
    Padel {
        events: Vec<Timed<padel::PadelLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        score: Option<tennis::TennisScore>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<padel::PadelFormat>,
    },
    Badminton {
        events: Vec<Timed<badminton::BadmintonLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        score: Option<RallyScore>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<badminton::BadmintonFormat>,
    },
    Squash {
        events: Vec<Timed<squash::SquashLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        score: Option<RallyScore>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        format: Option<squash::SquashFormat>,
    },
    TableTennis {
        events: Vec<Timed<table_tennis::TableTennisLiveEvent>>,
        #[serde(default)]
        #[cfg_attr(feature = "wasm", tsify(optional))]
        score: Option<RallyScore>,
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
    Padel {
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

/// Folds `input`'s events into a score. `side_ids` are the match's own sides.
pub fn fold(input: FoldInput, side_ids: &[String]) -> FoldOutput {
    fold_with(input, side_ids, None)
}

/// The score after each of `input`'s events, in order: what a timeline shows
/// beside every point. It holds a score per event, so it suits the sports
/// whose scores stay small however long the match.
pub fn fold_each(input: FoldInput, side_ids: &[String]) -> Vec<FoldOutput> {
    let mut scores = Vec::new();
    fold_with(input, side_ids, Some(&mut scores));
    scores
}

fn fold_with(
    input: FoldInput,
    side_ids: &[String],
    each: Option<&mut Vec<FoldOutput>>,
) -> FoldOutput {
    match input {
        FoldInput::Football {
            score,
            events,
            format,
        } => fold_sport::<Football>(score, events, format, side_ids, each, |score, winner| {
            FoldOutput::Football { score, winner }
        }),
        FoldInput::Cricket {
            score,
            events,
            format,
        } => fold_sport::<Cricket>(score, events, format, side_ids, each, |score, winner| {
            FoldOutput::Cricket { score, winner }
        }),
        FoldInput::Netball {
            score,
            events,
            format,
        } => fold_sport::<Netball>(score, events, format, side_ids, each, |score, winner| {
            FoldOutput::Netball { score, winner }
        }),
        FoldInput::Tennis {
            score,
            events,
            format,
        } => fold_sport::<Tennis>(score, events, format, side_ids, each, |score, winner| {
            FoldOutput::Tennis { score, winner }
        }),
        FoldInput::Padel {
            score,
            events,
            format,
        } => fold_sport::<Padel>(score, events, format, side_ids, each, |score, winner| {
            FoldOutput::Padel { score, winner }
        }),
        FoldInput::Badminton {
            score,
            events,
            format,
        } => fold_sport::<Badminton>(score, events, format, side_ids, each, |score, winner| {
            FoldOutput::Badminton { score, winner }
        }),
        FoldInput::Squash {
            score,
            events,
            format,
        } => fold_sport::<Squash>(score, events, format, side_ids, each, |score, winner| {
            FoldOutput::Squash { score, winner }
        }),
        FoldInput::TableTennis {
            score,
            events,
            format,
        } => fold_sport::<TableTennis>(score, events, format, side_ids, each, |score, winner| {
            FoldOutput::TableTennis { score, winner }
        }),
    }
}

/// `each` collects the score after every event, when asked for.
fn fold_sport<S: Sport>(
    score: Option<S::Score>,
    events: Vec<Timed<S::LiveEvent>>,
    format: Option<S::Format>,
    side_ids: &[String],
    mut each: Option<&mut Vec<FoldOutput>>,
    output: fn(S::Score, Option<String>) -> FoldOutput,
) -> FoldOutput
where
    S::Score: Clone,
{
    let mut score = score.unwrap_or_else(|| S::new_score(side_ids));
    for Timed { occurred_at, event } in &events {
        S::apply_event(&mut score, *occurred_at, event, format.as_ref());
        if let Some(each) = &mut each {
            each.push(output(score.clone(), S::winner(&score, side_ids)));
        }
    }
    let winner = S::winner(&score, side_ids);
    output(score, winner)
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
                score: None,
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
                let point = r#"{"occurred_at":"2023-11-14T22:13:20Z","event":{"kind":"Point","side_id":"a","server_side_id":"a"}}"#;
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
            assert!(won.server_side_id.is_some(), "{sport}");
        }
    }

    #[test]
    fn badminton_stops_at_thirty() {
        let point = |side: &str| Timed {
            occurred_at: Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
            event: badminton::BadmintonLiveEvent::Point(crate::rally::RallyPointEvent {
                side_id: side.into(),
                server_side_id: "a".into(),
                player_id: None,
            }),
        };
        let mut events: Vec<_> = ["a", "b"].repeat(29).into_iter().map(point).collect();
        events.push(point("b"));
        let input = FoldInput::Badminton {
            score: None,
            events,
            format: None,
        };
        let FoldOutput::Badminton { score, .. } = fold(input, &[]) else {
            panic!("expected badminton")
        };
        assert_eq!((score.games["a"][0], score.games["b"][0]), (29, 30));
        assert_eq!(score.games_won()["b"], 1);
    }

    /// Folding a log in two parts, passing the first part's score through JSON,
    /// gives the same score as folding it in one go.
    #[test]
    fn carries_on_from_a_score() {
        let at = r#""occurred_at":"2023-11-14T22:13:20Z""#;
        let ball = |over: u32, ball: u32, runs: u32| {
            format!(
                r#"{{{at},"event":{{"kind":"Delivery","over":{over},"ball":{ball},"bowler_player_id":"p",
                "striker_player_id":"s","non_striker_player_id":"n","runs_off_bat":{runs}}}}}"#
            )
        };
        let start = format!(
            r#"{{{at},"event":{{"kind":"InningsStart","batting_side_id":"a","bowling_side_id":"b"}}}}"#
        );
        // Tennis points have no `server_side_id`, and ignore it.
        let point = |side: &str| {
            format!(
                r#"{{{at},"event":{{"kind":"Point","side_id":"{side}",
                "server_side_id":"a"}}}}"#
            )
        };
        let goal = |side: &str| {
            format!(
                r#"{{{at},"event":{{"kind":"Goal","side_id":"{side}","own_goal":false,
                "penalty":false,"two_points":false}}}}"#
            )
        };
        let points: Vec<_> = "aababbbaaaabab"
            .repeat(5)
            .chars()
            .map(|c| point(&c.to_string()))
            .collect();
        let logs = [
            ("football", vec![goal("a"), goal("b"), goal("a")]),
            ("netball", vec![goal("a"), goal("b"), goal("a")]),
            (
                "cricket",
                std::iter::once(start)
                    .chain((0..15).map(|i| ball(i / 6, i % 6 + 1, i % 5)))
                    .collect(),
            ),
            ("tennis", points.clone()),
            ("badminton", points.clone()),
            ("squash", points.clone()),
            ("table_tennis", points),
        ];
        let sides = ["a".to_string(), "b".to_string()];
        let run = |sport: &str, score: Option<serde_json::Value>, events: &[String]| {
            let score = score.unwrap_or(serde_json::Value::Null);
            let input = format!(
                r#"{{"sport":"{sport}","score":{score},"events":[{}]}}"#,
                events.join(",")
            );
            serde_json::to_value(fold(serde_json::from_str(&input).unwrap(), &sides)).unwrap()
        };
        for (sport, events) in logs {
            let whole = run(sport, None, &events);
            for split in 0..=events.len() {
                let first = run(sport, None, &events[..split]);
                let both = run(sport, Some(first["score"].clone()), &events[split..]);
                assert_eq!(both, whole, "{sport} split at {split}");
            }
        }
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

    #[test]
    fn fold_each_gives_the_score_after_every_event() {
        let point = |side: &str| {
            format!(
                r#"{{"occurred_at":"2023-11-14T22:13:20Z","event":{{"kind":"Point","side_id":"{side}","server_side_id":"a"}}}}"#
            )
        };
        let events = ["a", "b", "b"].map(point).join(",");
        let input: FoldInput =
            serde_json::from_str(&format!(r#"{{"sport":"squash","events":[{events}]}}"#)).unwrap();
        let sides = ["a".to_string(), "b".to_string()];
        let scores = fold_each(input.clone(), &sides);
        let points: Vec<_> = scores
            .iter()
            .map(|output| {
                let FoldOutput::Squash { score, .. } = output else {
                    panic!("expected squash")
                };
                (score.games["a"][0], score.games["b"][0])
            })
            .collect();
        assert_eq!(points, [(1, 0), (1, 1), (1, 2)]);
        assert_eq!(scores.last(), Some(&fold(input, &sides)));
    }
}
