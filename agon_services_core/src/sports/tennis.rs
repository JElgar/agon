//! Tennis: its marker type. Scored as every racket sport is, so the rest is
//! shared (see [`super::racket`]).

use super::racket::racket_sport_record;

/// Tennis: the marker type its sport traits are implemented for.
pub struct Tennis;

racket_sport_record!(Tennis, "Tennis");
