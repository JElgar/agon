//! Table Tennis: its API types and `Sport` impl. Scored by the rally, so all but
//! the types is shared (see [`super::rally`]).

use agon_core::table_tennis::{TableTennisFormat, TableTennisLiveEvent};
use agon_services_core::sports::table_tennis::{TableTennis, TableTennisFormatRecord};

use super::rally::rally_sport;

rally_sport!(
    TableTennis,
    core: table_tennis,
    score: TableTennisScore,
    format: TableTennisFormat,
    event: TableTennisLiveEvent,
    record: TableTennisFormatRecord { games_to_win, points_per_game },
    events: {
        Point(point_to_record, point_from_record),
        OpeningServe(opening_serve_to_record, opening_serve_from_record),
    }
);
