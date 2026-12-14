//! Agon shared domain crate.
//!
//! Holds the DynamoDB single-table data access layer (`dao`), the OpenSearch stats/match store (`opensearch`), the FCM push client (`push`) and the rating engine
//! (`rating`), all used by the API service and the async worker. No
//! web-framework dependencies.

pub mod dao;
pub mod error;
pub mod id;
pub mod opensearch;
pub mod push;
pub mod rating;
pub mod series;
pub mod sports;
pub mod standings;
pub mod telemetry;
pub mod tournament;
