//! Table Tennis: its API type names. Scored as every racket sport is, so the rest
//! is shared (see [`super::racket`]).

use agon_services_core::sports::table_tennis::TableTennis;

use super::racket::racket_sport;

racket_sport!(
    TableTennis,
    core: agon_core::table_tennis::TableTennis,
    score: TableTennisScore,
    format: TableTennisFormat,
    event: TableTennisLiveEvent
);
