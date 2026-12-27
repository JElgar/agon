//! Squash: its API types and `Sport` impl. Scored by the rally, so all but
//! the types is shared (see [`super::rally`]).

use agon_core::squash::{SquashFormat, SquashLiveEvent};
use agon_services_core::sports::squash::{Squash, SquashFormatRecord};

use super::rally::rally_sport;

rally_sport!(
    Squash,
    core: squash,
    score: SquashScore,
    format: SquashFormat,
    event: SquashLiveEvent,
    record: SquashFormatRecord { games_to_win, points_per_game },
    events: { Point(point_to_record, point_from_record) }
);
