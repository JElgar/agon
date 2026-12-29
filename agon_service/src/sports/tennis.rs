//! Tennis: its API type names. Scored as every racket sport is, so the rest
//! is shared (see [`super::racket`]).

use agon_services_core::sports::tennis::Tennis;

use super::racket::racket_sport;

racket_sport!(
    Tennis,
    core: agon_core::tennis::Tennis,
    score: TennisScore,
    format: TennisFormat,
    event: TennisLiveEvent
);
