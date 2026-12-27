//! Badminton: its API types and `Sport` impl. Scored by the rally, so all but
//! the types is shared (see [`super::rally`]).

use agon_core::badminton::{BadmintonFormat, BadmintonLiveEvent};
use agon_services_core::sports::badminton::{Badminton, BadmintonFormatRecord};

use super::rally::rally_sport;

rally_sport!(
    Badminton,
    core: badminton,
    score: BadmintonScore,
    format: BadmintonFormat,
    event: BadmintonLiveEvent,
    record: BadmintonFormatRecord { games_to_win, points_per_game, point_cap },
    events: { Point(point_to_record, point_from_record) }
);
