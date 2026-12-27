//! Squash: the format and event types and the sport's rules. Points fold
//! into a [`RallyScore`] with the scoring shared by every rally-scored sport
//! (see [`crate::rally`]).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::rally::{self, RallyPointEvent, RallyRules, RallyScore, RallySport};
use crate::sport::Sport;

/// How a match is scored. By default, best of 5 games to 11 points, two clear.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct SquashFormat {
    /// Games a side must win to take the match: 3 for best of five. Leave
    /// out to play until the scorer ends the match, won by whoever has more
    /// games.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub games_to_win: Option<u32>,
    /// Points a side needs to win a game, two clear. Normally 11.
    pub points_per_game: u32,
}

impl Default for SquashFormat {
    fn default() -> Self {
        Self {
            games_to_win: Some(3),
            points_per_game: 11,
        }
    }
}

/// Squash live-scoring events, discriminated by `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Union))]
#[cfg_attr(feature = "openapi", oai(one_of, discriminator_name = "kind"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[serde(tag = "kind")]
pub enum SquashLiveEvent {
    Point(RallyPointEvent),
}

/// Squash's [`Sport`] implementation.
pub struct Squash;

impl Sport for Squash {
    type Score = RallyScore;
    type Format = SquashFormat;
    type LiveEvent = SquashLiveEvent;

    fn new_score(side_ids: &[String]) -> RallyScore {
        RallyScore::new(side_ids)
    }

    fn apply_event(
        score: &mut RallyScore,
        _occurred_at: DateTime<Utc>,
        event: &SquashLiveEvent,
        format: Option<&SquashFormat>,
    ) {
        let format = format.cloned().unwrap_or_default();
        let SquashLiveEvent::Point(point) = event;
        rally::apply_point::<Self>(score, point, &format);
    }

    fn revert_event(
        score: &mut RallyScore,
        event: &SquashLiveEvent,
        previous: Option<&SquashLiveEvent>,
        format: Option<&SquashFormat>,
        side_ids: &[String],
    ) -> bool {
        let format = format.cloned().unwrap_or_default();
        let SquashLiveEvent::Point(point) = event;
        let previous = previous.map(|SquashLiveEvent::Point(p)| p);
        rally::revert_point::<Self>(score, point, previous, &format, side_ids)
    }

    fn winner(score: &RallyScore, side_ids: &[String]) -> Option<String> {
        rally::winner(score, side_ids)
    }
}

impl RallySport for Squash {
    fn rules(format: &SquashFormat) -> RallyRules {
        RallyRules {
            games_to_win: format.games_to_win,
            points_per_game: format.points_per_game,
            point_cap: None,
        }
    }

    /// Winning a rally wins the serve.
    fn serve_changes(_: &RallyScore, point: &RallyPointEvent, _: &SquashFormat) -> bool {
        point.side_id != point.server_side_id
    }
}
