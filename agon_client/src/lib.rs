//! Agon's shared HTTP client. The generated transport stays private.
mod generated {
    include!(concat!(env!("OUT_DIR"), "/api.rs"));
}
pub mod models {
    pub use crate::generated::types::*;
    include!(concat!(env!("OUT_DIR"), "/unions.rs"));
}
mod client;
pub use client::{Client, Error, Event, LiveEvent};

/// Typed HTTP operations for the full service contract.
pub mod api {
    use crate::{Client, Error, client::finish, models as types};
    include!(concat!(env!("OUT_DIR"), "/endpoints.rs"));
}
pub use client::Pairing;

mod bridge;
pub use bridge::Reply;
