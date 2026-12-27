//! Badminton: the format and event types and the sport's rules. Points fold
//! into a [`RallyScore`] with the scoring shared by every rally-scored sport
//! (see [`crate::rally`]).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::rally::{self, RallyPointEvent, RallyRules, RallyScore, RallySport, Serve};
use crate::sport::Sport;

/// How a match is scored. By default, best of 3 games to 21 points, two clear, first to 30 at 29 all.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct BadmintonFormat {
    /// Games a side must win to take the match: 2 for best of three. Leave
    /// out to play until the scorer ends the match, won by whoever has more
    /// games.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub games_to_win: Option<u32>,
    /// Points a side needs to win a game, two clear. Normally 21.
    pub points_per_game: u32,
    /// The score that wins a game without being two clear. Normally 30.
    pub point_cap: u32,
}

impl Default for BadmintonFormat {
    fn default() -> Self {
        Self {
            games_to_win: Some(2),
            points_per_game: 21,
            point_cap: 30,
        }
    }
}

/// Badminton live-scoring events, discriminated by `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Union))]
#[cfg_attr(feature = "openapi", oai(one_of, discriminator_name = "kind"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[serde(tag = "kind")]
pub enum BadmintonLiveEvent {
    Point(RallyPointEvent),
    /// Who is serving the next rally.
    Serve(Serve),
}

/// Badminton's [`Sport`] implementation.
pub struct Badminton;

impl Sport for Badminton {
    type Score = RallyScore;
    type Format = BadmintonFormat;
    type LiveEvent = BadmintonLiveEvent;

    fn new_score() -> RallyScore {
        RallyScore::default()
    }

    fn apply_event(
        score: &mut RallyScore,
        _occurred_at: DateTime<Utc>,
        event: &BadmintonLiveEvent,
        format: Option<&BadmintonFormat>,
    ) {
        let format = format.cloned().unwrap_or_default();
        match event {
            BadmintonLiveEvent::Point(point) => rally::apply_point::<Self>(score, point, &format),
            BadmintonLiveEvent::Serve(serve) => rally::apply_serve::<Self>(score, serve, &format),
        }
    }

    fn winner(score: &RallyScore, side_ids: &[String]) -> Option<String> {
        rally::winner(score, side_ids)
    }
}

impl RallySport for Badminton {
    fn rules(format: &BadmintonFormat) -> RallyRules {
        RallyRules {
            games_to_win: format.games_to_win,
            points_per_game: format.points_per_game,
            point_cap: Some(format.point_cap),
        }
    }

    /// Winning a rally wins the serve.
    fn next_server(_: &RallyScore, rally_winner: &str, _: &BadmintonFormat) -> Option<String> {
        Some(rally_winner.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_corrected_server_serves_until_the_next_rally_is_won() {
        let point = BadmintonLiveEvent::Point(RallyPointEvent {
            side_id: "a".into(),
            player_id: None,
        });
        let serve = BadmintonLiveEvent::Serve(Serve {
            serving_side_id: "b".into(),
            receiving_side_id: "a".into(),
        });
        let mut score = Badminton::new_score();
        for (event, server) in [(&serve, "b"), (&point, "a"), (&serve, "b"), (&point, "a")] {
            Badminton::apply_event(&mut score, Utc::now(), event, None);
            assert_eq!(score.server_side_id.as_deref(), Some(server));
        }
        assert_eq!(score.games["a"], vec![2]);
    }
}
