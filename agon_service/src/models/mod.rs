//! Shared OpenAPI request and response models, grouped by feature.

mod assets;
mod comments;
mod devices;
mod discovery;
mod error;
mod joining;
mod match_input;
mod matches;
mod scores;
mod series;
mod team_invites;
mod teams;
mod tournaments;
mod users;

pub(crate) use assets::*;
pub(crate) use comments::*;
pub(crate) use devices::*;
pub(crate) use discovery::*;
pub(crate) use error::*;
pub(crate) use joining::*;
pub(crate) use match_input::*;
pub(crate) use matches::*;
pub(crate) use scores::*;
pub(crate) use series::*;
pub(crate) use team_invites::*;
pub(crate) use teams::*;
pub(crate) use tournaments::*;
pub(crate) use users::*;
