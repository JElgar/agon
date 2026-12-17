//! Platform-independent scoring, team building, feed and profile rules.
//! Plain data in, data out — no DAO/API types, so a backend crate maps its
//! own wire types onto these to use them (see `agon_service::sports`).

pub mod football;
pub mod home;
pub mod team_builder;
