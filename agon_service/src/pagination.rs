//! Page limits, search offsets and search error handling.

use poem::Result;
use poem::http::StatusCode;
use tracing::error;

/// Whether an ISO-8601 `starts_at` falls within an optional `[from, to]` range
/// (inclusive). A missing bound is unbounded on that side; an unparseable
/// timestamp is treated as in-range (don't silently drop a real feed item over
/// a formatting quirk).
pub(crate) fn within_range(
    starts_at: &str,
    from: Option<chrono::DateTime<chrono::Utc>>,
    to: Option<chrono::DateTime<chrono::Utc>>,
) -> bool {
    if from.is_none() && to.is_none() {
        return true;
    }
    let Ok(ts) = starts_at.parse::<chrono::DateTime<chrono::Utc>>() else {
        return true;
    };
    if let Some(from) = from
        && ts < from
    {
        return false;
    }
    if let Some(to) = to
        && ts > to
    {
        return false;
    }
    true
}

/// Default page size when the client does not specify a limit.
const DEFAULT_PAGE_LIMIT: u32 = 20;

/// Hard cap so a client cannot request an unbounded page.
pub(crate) const MAX_PAGE_LIMIT: u32 = 50;

/// Hard cap on a feed page, tighter than `MAX_PAGE_LIMIT`: at
/// `agon_services_core::dao::audience::MAX_KNOWN_PLAYERS` (5) known participants per
/// match, 20 matches is exactly `BATCH_GET_MAX` (100) — the largest page that
/// still hydrates `known_participants` in a single `BatchGetItem`, regardless
/// of how full every match's list happens to be.
const FEED_MAX_PAGE_LIMIT: u32 = 20;

/// Clamps a client-supplied limit to `[_, MAX_PAGE_LIMIT]`, defaulting when absent.
pub(crate) fn page_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(DEFAULT_PAGE_LIMIT).min(MAX_PAGE_LIMIT)
}

/// Clamps a client-supplied feed-page limit to `[_, FEED_MAX_PAGE_LIMIT]`.
pub(crate) fn feed_page_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(DEFAULT_PAGE_LIMIT).min(FEED_MAX_PAGE_LIMIT)
}

/// Decode a search-endpoint cursor into a zero-based offset. Search pagination
/// is offset-based, so unlike the DynamoDB `LastEvaluatedKey`
/// cursors elsewhere, the cursor is simply the stringified next offset. An
/// absent cursor means the first page; a malformed one is an error the caller
/// surfaces as a 400.
pub(crate) fn search_offset(cursor: Option<&str>) -> Result<u32, ()> {
    match cursor {
        Some(raw) => raw.parse::<u32>().map_err(|_| ()),
        None => Ok(0),
    }
}

/// Turn a search index's `next_offset` into the opaque cursor string returned to
/// clients (`None` => no more pages).
pub(crate) fn search_cursor(next_offset: Option<u32>) -> Option<String> {
    next_offset.map(|o| o.to_string())
}

/// Map an OpenSearch error to a 500 (an index outage is our problem, not the
/// client's).
pub(crate) fn opensearch_internal(
    err: agon_services_core::opensearch::OpenSearchError,
) -> poem::Error {
    error!("opensearch error: {err}");
    poem::Error::from_status(StatusCode::INTERNAL_SERVER_ERROR)
}
