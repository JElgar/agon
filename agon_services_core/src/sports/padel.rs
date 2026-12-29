//! Padel: its `SportRecord` impl. Scored as tennis is, so its stored types are
//! tennis's (see [`super::tennis`]).

use super::tennis::tennis_sport_record;

/// Padel: the marker type its sport traits are implemented for.
pub struct Padel;

tennis_sport_record!(Padel, "Padel");
