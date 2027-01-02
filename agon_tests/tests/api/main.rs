//! Integration tests for the Agon API.
//!
//! These run against a live service (`AGON_SERVICE_URL`) backed by real
//! DynamoDB, using the generated OpenAPI client. Each test authenticates as a
//! freshly-created user, signing an ES256 JWT with the test private key
//! (`AGON_TEST_JWT_PRIVATE_KEY`) that the service trusts via its static JWK set,
//! so tests are independent and can run against a shared environment without
//! colliding.
//!
//! One Cargo target keeps shared setup and the generated client in a single
//! binary. Filter by module with e.g. `cargo test --manifest-path
//! agon_tests/Cargo.toml --test api -- scores::`.

mod assets;
mod comments;
mod convert_to_tournament;
mod feed;
mod follows;
mod invitations;
mod join_links;
mod live_scoring;
mod live_undo;
mod match_roles;
mod match_search;
mod match_validation;
mod matches;
mod metrics;
mod notifications;
mod player_stats;
mod ranked;
mod ranked_roster;
mod scores;
mod search;
mod series;
mod support;
mod team_join;
mod team_invites;
mod team_roles;
mod teams;
mod tournament_cancel;
mod tournament_feed;
mod tournament_joining;
mod users;
mod waitlist;
