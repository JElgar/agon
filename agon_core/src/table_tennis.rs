//! Table tennis: the format and event types and the sport's rules. Points fold
//! into a [`RallyScore`] with the scoring shared by every rally-scored sport
//! (see [`crate::rally`]).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::rally::{
    self, GameAfterPoint, RallyPointEvent, RallyRules, RallyScore, RallySport, Serve,
};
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
        let TableTennisLiveEvent::Point(point) = event;
        rally::apply_point::<Self>(score, point, &format);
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

    /// The serve changes sides every two points, then every point once both
    /// sides are one short of the target. Whoever received first in one game
    /// serves first in the next.
    fn next_serve(
        point: &RallyPointEvent,
        game: GameAfterPoint,
        format: &TableTennisFormat,
    ) -> Serve {
        let changes = |a, b| serve_changes(a, b, format);
        let before = changes(game.winner - 1, game.loser);
        let after = if game.over {
            // The opening serve again, the other way round.
            1
        } else {
            changes(game.winner, game.loser)
        };
        if before % 2 == after % 2 {
            point.serve.clone()
        } else {
            point.serve.swapped()
        }
    }
}

/// How many times the serve has changed sides in a game at `a` points to `b`.
fn serve_changes(a: u32, b: u32, format: &TableTennisFormat) -> u32 {
    let deuce = format.points_per_game.saturating_sub(1);
    if a >= deuce && b >= deuce {
        a + b - deuce
    } else {
        (a + b) / 2
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    /// Folds a character per point won, with `first` serving the first and
    /// every other point served by the score's own `next_serve`. The second
    /// value is who serves each point, then the one after: `-` is nobody.
    fn play(points: &str, first: &str, format: &TableTennisFormat) -> (RallyScore, String) {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let mut score = TableTennis::new_score();
        let mut serve = Serve {
            serving_side_id: "a".into(),
            receiving_side_id: "b".into(),
        }
        .by(first);
        let mut servers = serve.serving_side_id.clone();
        for side in points.chars() {
            let point = TableTennisLiveEvent::Point(RallyPointEvent {
                side_id: side.into(),
                serve: serve.clone(),
                player_id: None,
            });
            TableTennis::apply_event(&mut score, at, &point, Some(format));
            match &score.next_serve {
                Some(next) => serve = next.clone(),
                None => return (score, servers + "-"),
            }
            servers += &serve.serving_side_id;
        }
        (score, servers)
    }

    fn servers(points: &str) -> String {
        play(points, "a", &TableTennisFormat::default()).1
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
        let (_, served) = play("abababbab", "a", &format);
        // 3-4, 4-4, 4-5 and 5-5.
        assert_eq!(&served[7..], "bab");
    }

    #[test]
    fn the_first_receiver_is_expected_to_serve_first_in_the_next_game() {
        let game = "a".repeat(11);
        assert_eq!(&servers(&format!("{game}bbb"))[11..], "bbaa");
        assert_eq!(&servers(&game.repeat(2))[22..], "a");
        assert_eq!(&servers(&game.repeat(3))[33..], "-");
        // The same after a game that went past ten all.
        let long = format!("{}aa", "ab".repeat(10));
        assert_eq!(&servers(&long)[22..], "b");
        assert_eq!(&play(&long, "b", &Default::default()).1[22..], "a");
    }

    #[test]
    fn a_game_opened_by_the_other_side_carries_on_from_there() {
        let mut score = play(&"a".repeat(11), "a", &Default::default()).0;
        assert_eq!(score.next_serve.as_ref().unwrap().serving_side_id, "b");
        let mut serve = score.next_serve.clone().unwrap().swapped();
        let mut served = String::new();
        for _ in 0..4 {
            served += &serve.serving_side_id;
            let point = RallyPointEvent {
                side_id: "a".into(),
                serve,
                player_id: None,
            };
            rally::apply_point::<TableTennis>(&mut score, &point, &Default::default());
            serve = score.next_serve.clone().unwrap();
        }
        assert_eq!(served, "aabb");
    }
}
