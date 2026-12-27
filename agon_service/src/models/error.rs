use poem_openapi::{Enum, Object};

/// Stable error codes for clients that can recover from a failed request.
/// Only side_full and match_full offer a waiting list.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub(crate) enum ApiErrorKind {
    ValidationError,
    Forbidden,
    NotFound,
    AlreadyOnRoster,
    SideFull,
    MatchFull,
    InvalidCode,
    NotConfigured,
}

/// Clients should branch on the HTTP status and kind, and display the message.
#[derive(Object)]
pub(crate) struct ApiError {
    pub(crate) kind: ApiErrorKind,
    pub(crate) message: String,
}

impl ApiError {
    pub(crate) fn new(kind: ApiErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

/// JSON-wrapped error body, used instead of `PlainText<String>` on every
/// non-2xx response of the endpoints a paired device (the Garmin watch
/// app) calls. `Communications.makeWebRequest` checks the actual
/// response `Content-Type` header against the `:responseType` the device
/// requested, and — confirmed from a real device — refuses to deliver
/// the real HTTP status at all when they don't match: a `PlainText`
/// (`text/plain`) error body on an endpoint requested as JSON came back
/// as a synthetic `-400`/`INVALID_HTTP_BODY_IN_NETWORK_RESPONSE`
/// instead of the real `409`/`403`/`404`/etc., which the device has no
/// way to distinguish or react to (see docs/garmin-live-scoring.md).
/// Scoped to just the watch-facing endpoints for now — the same masking
/// would apply to any other endpoint's `PlainText` error body too, but
/// only these are reachable with `device_scope` set (`require_all`),
/// and a broader switch is a bigger, separate change (also: `require_all`
/// itself, and any other generic `poem::Error` a handler propagates via
/// `?` rather than a named response variant, still renders as
/// `text/plain` by Poem's own default and isn't covered by this either —
/// see docs/garmin-live-scoring.md's residual-gap note).
#[derive(Object)]
pub(crate) struct ErrorMessage {
    pub(crate) message: String,
}
