//! Page limits, search offsets and search error handling.

use chrono::{DateTime, Utc};
use poem::Result;
use poem::http::StatusCode;
use tracing::error;

/// Inclusive range with optional bounds. Keep malformed timestamps in the feed
/// so formatting errors do not silently hide items.
pub(crate) fn within_range(
    starts_at: &str,
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
) -> bool {
    if from.is_none() && to.is_none() {
        return true;
    }
    let Ok(ts) = starts_at.parse::<DateTime<Utc>>() else {
        return true;
    };
    from.is_none_or(|start| ts >= start) && to.is_none_or(|end| ts <= end)
}

const DEFAULT_PAGE_LIMIT: u32 = 20;

pub(crate) const MAX_PAGE_LIMIT: u32 = 50;

/// At five known participants per match, 20 matches fit in one 100-item batch read.
const FEED_MAX_PAGE_LIMIT: u32 = 20;

pub(crate) fn page_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(DEFAULT_PAGE_LIMIT).min(MAX_PAGE_LIMIT)
}

pub(crate) fn feed_page_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(DEFAULT_PAGE_LIMIT).min(FEED_MAX_PAGE_LIMIT)
}

/// Search cursors are zero-based offsets. Missing starts at zero, malformed returns 400.
pub(crate) fn search_offset(cursor: Option<&str>) -> Result<u32, ()> {
    match cursor {
        Some(raw) => raw.parse::<u32>().map_err(|_| ()),
        None => Ok(0),
    }
}

pub(crate) fn search_cursor(next_offset: Option<u32>) -> Option<String> {
    next_offset.map(|o| o.to_string())
}

pub(crate) fn opensearch_internal(
    err: agon_services_core::opensearch::OpenSearchError,
) -> poem::Error {
    error!("opensearch error: {err}");
    poem::Error::from_status(StatusCode::INTERNAL_SERVER_ERROR)
}
