//! Table tennis: the format and event types and the sport's rules. Points fold
//! into a [`RallyScore`] with the scoring shared by every rally-scored sport
//! (see [`crate::rally`]).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::rally::{self, OpeningServe, RallyPointEvent, RallyRules, RallyScore, RallySport};
use crate::sport::Sport;

/// How a match is scored. By default, best of 5 games to 11 points, two clear.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct TableTennisFormat {
    /// Games a side must win to take the match: 3 for best of five. Leave
    /// out to play until the scorer ends the match, won by whoever has more
    /// games.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub games_to_win: Option<u32>,
    /// Points a side needs to win a game, two clear. Normally 11.
    pub points_per_game: u32,
}

impl Default for TableTennisFormat {
    fn default() -> Self {
        Self {
            games_to_win: Some(3),
            points_per_game: 11,
        }
    }
}

/// Table tennis live-scoring events, discriminated by `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Union))]
#[cfg_attr(feature = "openapi", oai(one_of, discriminator_name = "kind"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[serde(tag = "kind")]
pub enum TableTennisLiveEvent {
    Point(RallyPointEvent),
    /// Who serves first in the match, which decides every later server.
    OpeningServe(OpeningServe),
}

/// Table tennis's [`Sport`] implementation.
pub struct TableTennis;

impl Sport for TableTennis {
    type Score = RallyScore;
    type Format = TableTennisFormat;
    type LiveEvent = TableTennisLiveEvent;

    fn new_score() -> RallyScore {
        RallyScore::default()
    }

    fn apply_event(
        score: &mut RallyScore,
        _occurred_at: DateTime<Utc>,
        event: &TableTennisLiveEvent,
        format: Option<&TableTennisFormat>,
    ) {
        let format = format.cloned().unwrap_or_default();
        match event {
            TableTennisLiveEvent::Point(point) => {
                rally::apply_point::<Self>(score, point, &format);
            }
            TableTennisLiveEvent::OpeningServe(serve) => {
                if score.winner_side_id.is_none() {
                    score.opening_serve = Some(serve.clone());
                    score.server_side_id = server(score, &format);
                }
            }
        }
    }

    fn winner(score: &RallyScore, side_ids: &[String]) -> Option<String> {
        rally::winner(score, side_ids)
    }
}

impl RallySport for TableTennis {
    fn rules(format: &TableTennisFormat) -> RallyRules {
        RallyRules {
            games_to_win: format.games_to_win,
            points_per_game: format.points_per_game,
            point_cap: None,
        }
    }

    fn next_server(score: &RallyScore, _: &str, format: &TableTennisFormat) -> Option<String> {
        server(score, format)
    }
}

/// Whose serve it is. The serve changes sides every two points, then every
/// point once both sides are one short of the target. Whoever received first
/// in one game serves first in the next.
fn server(score: &RallyScore, format: &TableTennisFormat) -> Option<String> {
    let first = score.opening_serve.as_ref()?;
    let [serving, receiving] = [&first.serving_side_id, &first.receiving_side_id];
    let [a, b] = [serving, receiving].map(|id| score.current_points(id));
    let deuce = format.points_per_game.saturating_sub(1);
    let changes = if a >= deuce && b >= deuce {
        a + b - deuce
    } else {
        (a + b) / 2
    };
    let swapped = (score.games_finished() + changes as usize) % 2 == 1;
    Some(if swapped { receiving } else { serving }.clone())
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn opening(serving: &str, receiving: &str) -> TableTennisLiveEvent {
        TableTennisLiveEvent::OpeningServe(OpeningServe {
            serving_side_id: serving.into(),
            receiving_side_id: receiving.into(),
        })
    }

    fn point(side: char) -> TableTennisLiveEvent {
        TableTennisLiveEvent::Point(RallyPointEvent {
            side_id: side.into(),
            player_id: None,
        })
    }

    fn fold(events: impl IntoIterator<Item = TableTennisLiveEvent>) -> RallyScore {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let events: Vec<_> = events.into_iter().map(|e| (at, e)).collect();
        TableTennis::from_events(&events, None)
    }

    /// The server before each point of `points`, and after the last, with `a`
    /// serving first. `-` is no server.
    fn servers(points: &str) -> String {
        (0..=points.len())
            .map(|n| {
                let log = std::iter::once(opening("a", "b")).chain(points[..n].chars().map(point));
                fold(log).server_side_id.unwrap_or("-".into())
            })
            .collect()
    }

    #[test]
    fn the_serve_changes_every_two_points() {
        assert_eq!(servers("aaaaab"), "aabbaab");
    }

    #[test]
    fn the_serve_changes_every_point_from_ten_all() {
        let ten_all = "ab".repeat(10);
        let served = servers(&format!("{ten_all}abab"));
        // Points 19 and 20 are b's, then a, b, a, b.
        assert_eq!(&served[18..], "bbababa");
    }

    #[test]
    fn a_shorter_game_reaches_every_point_serving_sooner() {
        let format = TableTennisFormat {
            points_per_game: 5,
            ..Default::default()
        };
        let score = |a, b| RallyScore {
            games: [("a".into(), vec![a]), ("b".into(), vec![b])].into(),
            opening_serve: Some(OpeningServe {
                serving_side_id: "a".into(),
                receiving_side_id: "b".into(),
            }),
            ..Default::default()
        };
        let served =
            [(3, 4), (4, 4), (5, 4), (5, 5)].map(|(a, b)| server(&score(a, b), &format).unwrap());
        assert_eq!(served, ["b", "a", "b", "a"]);
    }

    #[test]
    fn the_first_receiver_serves_first_in_the_next_game() {
        let game = "a".repeat(11);
        assert_eq!(&servers(&format!("{game}bbb"))[11..], "bbaa");
        assert_eq!(&servers(&game.repeat(2))[22..], "a");
        assert_eq!(&servers(&game.repeat(3))[33..], "-");
    }

    #[test]
    fn the_server_is_unknown_until_the_opening_serve_is_recorded() {
        assert_eq!(fold("ab".chars().map(point)).server_side_id, None);
        let late = fold("ab".chars().map(point).chain([opening("a", "b")]));
        assert_eq!(late.server_side_id.as_deref(), Some("b"));
    }
}
