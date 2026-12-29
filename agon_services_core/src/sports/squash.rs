//! Squash: its marker type. Scored as every racket sport is, so the rest is
//! shared (see [`super::racket`]).

use super::racket::racket_sport_record;

/// Squash: the marker type its sport traits are implemented for.
pub struct Squash;

racket_sport_record!(Squash, "Squash");
