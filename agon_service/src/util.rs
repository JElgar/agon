//! Timestamps and IDs for service writes.

/// Current time as an RFC-3339 / ISO-8601 UTC string (sortable; used in keys).
pub(crate) fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Generate a new opaque id. Thin wrapper over `agon_services_core::id::new_id` —
/// shared with `agon_worker`'s series-occurrence generation, which needed the
/// same random-id generation once it stopped deriving occurrence match ids
/// from a hash (see `agon_services_core::dao::series_ops`'s doc comment).
pub(crate) fn new_id() -> String {
    agon_services_core::id::new_id()
}
