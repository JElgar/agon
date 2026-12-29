//! Padel: its API type names. Scored as every racket sport is, so the rest
//! is shared (see [`super::racket`]).

use agon_services_core::sports::padel::Padel;

use super::racket::racket_sport;

racket_sport!(
    Padel,
    core: agon_core::padel::Padel,
    score: PadelScore,
    format: PadelFormat,
    event: PadelLiveEvent
);
