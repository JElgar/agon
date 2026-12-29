//! Squash: its API type names. Scored as every racket sport is, so the rest
//! is shared (see [`super::racket`]).

use agon_services_core::sports::squash::Squash;

use super::racket::racket_sport;

racket_sport!(
    Squash,
    core: agon_core::squash::Squash,
    score: SquashScore,
    format: SquashFormat,
    event: SquashLiveEvent
);
