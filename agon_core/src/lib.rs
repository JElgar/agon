//! Logic shared across every target (backend, web via wasm, mobile later):
//! sport scoring — folding live events into a score, and deriving a winner
//! from one — and the auto team builder.
//! Plain data in, data out — no DAO/API types, so a backend crate maps its
//! own wire types onto these to use them (see `agon_service::sports`).

pub mod badminton;
pub mod cricket;
pub mod fold;
pub mod football;
pub mod netball;
pub mod padel;
pub mod racket;
pub mod reconcile;
pub mod scope;
pub mod sport;
pub mod squash;
pub mod table_tennis;
pub mod team_builder;
pub mod tennis;
