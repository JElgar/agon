//! Badminton: its API type names. Scored as every racket sport is, so the rest
//! is shared (see [`super::racket`]).

use agon_services_core::sports::badminton::Badminton;

use super::racket::racket_sport;

racket_sport!(
    Badminton,
    core: agon_core::badminton::Badminton,
    score: BadmintonScore,
    format: BadmintonFormat,
    event: BadmintonLiveEvent
);
