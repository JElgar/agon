//! Table tennis: the format and event types and the sport's rules. Points fold
//! into a [`RallyScore`] with the scoring shared by every rally-scored sport
//! (see [`crate::rally`]).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::rally::{self, RallyPointEvent, RallyRules, RallyScore};
use crate::sport::Sport;

/// How a match is scored. By default, best of 5 games to 11 points, two clear.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct TableTennisFormat {
    /// Games a side must win to take the match: 3 for best of five.
    pub games_to_win: u32,
    /// Points a side needs to win a game, two clear. Normally 11.
    pub points_per_game: u32,
}

impl Default for TableTennisFormat {
    fn default() -> Self {
        Self {
            games_to_win: 3,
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
        occurred_at: DateTime<Utc>,
        event: &TableTennisLiveEvent,
        format: Option<&TableTennisFormat>,
    ) {
        let TableTennisLiveEvent::Point(point) = event;
        let format = format.cloned().unwrap_or_default();
        let rules = RallyRules {
            games_to_win: format.games_to_win,
            points_per_game: format.points_per_game,
            point_cap: None,
            rally_winner_serves: false,
        };
        rally::apply_point(score, occurred_at, point, rules);
    }

    fn winner(score: &RallyScore, side_ids: &[String]) -> Option<String> {
        rally::winner(score, side_ids)
    }
}
