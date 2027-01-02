//! Timestamps and IDs for service writes.

pub(crate) use agon_services_core::id::new_id;

/// Current time as an RFC-3339 / ISO-8601 UTC string (sortable; used in keys).
pub(crate) fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
