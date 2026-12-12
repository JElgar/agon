//! Request logging, metrics and admin access checks.

use crate::{admin, auth};
use agon_services_core::dao;
use poem::http::{StatusCode, Uri};
use poem::{Endpoint, Error, IntoResponse, Request, Response, Result};
use tracing::info;

/// Request bodies longer than this are truncated before logging, so one
/// oversized payload can't blow up a log line (the field still names the
/// original length).
const MAX_LOGGED_BODY_CHARS: usize = 2048;

fn log_request(
    method: &str,
    uri: &Uri,
    status: StatusCode,
    latency: std::time::Duration,
    sub: Option<&str>,
    body: Option<&str>,
    error: Option<&str>,
) {
    info!(
        method,
        path = uri.path(),
        query = uri.query().unwrap_or(""),
        status = status.as_u16(),
        latency_ms = latency.as_millis() as u64,
        user.sub = sub.unwrap_or_default(),
        body = body.unwrap_or_default(),
        error = error.unwrap_or_default(),
        "Request complete"
    );
}

/// Request metrics recorded on the global OTel meter (exported via OTLP; see
/// agon_services_core::telemetry). Built once and reused so the instruments are stable.
///
/// Metric attributes are deliberately restricted to `http.request.method` and
/// `http.response.status_code` — low, bounded cardinality. The concrete request
/// path (which embeds IDs) is attached to the span instead, not the metrics, so
/// we don't blow up the Prometheus series count.
struct RequestMetrics {
    /// Total requests handled, by method + status.
    count: opentelemetry::metrics::Counter<u64>,
    /// Request duration in seconds, by method + status.
    duration: opentelemetry::metrics::Histogram<f64>,
}

impl RequestMetrics {
    fn global() -> &'static RequestMetrics {
        use std::sync::OnceLock;
        static METRICS: OnceLock<RequestMetrics> = OnceLock::new();
        METRICS.get_or_init(|| {
            let meter = opentelemetry::global::meter("agon-service");
            RequestMetrics {
                count: meter
                    .u64_counter("http.server.request.count")
                    .with_description("Total HTTP requests handled")
                    .build(),
                duration: meter
                    .f64_histogram("http.server.request.duration")
                    .with_description("HTTP request duration")
                    .with_unit("s")
                    .build(),
            }
        })
    }
}

/// Gatekeeps every `/admin/...` route in one place, so `AdminApi`'s handlers
/// don't each call `admin::require_admin` themselves. Verifies the bearer
/// token and checks `is_admin` here, before the request ever reaches
/// poem-openapi's routing; anything outside `/admin` passes straight
/// through. Must sit inside (run after) the `.data(dao)`/`.data(verifier)`
/// layers in the `Route` chain below, since it reads both from request data.
pub(crate) async fn admin_auth_middleware<E: Endpoint>(next: E, req: Request) -> Result<Response> {
    if !req.uri().path().starts_with("/admin") {
        return next.call(req).await.map(IntoResponse::into_response);
    }

    let token = req
        .headers()
        .get(poem::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(|| Error::from_string("missing bearer token", StatusCode::UNAUTHORIZED))?;

    let verifier = req
        .data::<auth::JwtVerifier>()
        .expect("JwtVerifier missing from request data");
    let claims = verifier.verify(token).await.map_err(|err| {
        Error::from_string(format!("Invalid JWT: {}", err.0), StatusCode::UNAUTHORIZED)
    })?;

    let dao = req
        .data::<dao::Dao>()
        .expect("Dao missing from request data");
    admin::require_admin(dao, &claims).await?;

    next.call(req).await.map(IntoResponse::into_response)
}

pub(crate) async fn log_middleware<E: Endpoint>(next: E, mut req: Request) -> Result<Response> {
    use opentelemetry::KeyValue;
    use std::time::Instant;

    let uri = req.uri().clone();
    let method = req.method().to_string();
    // Unverified — just for log correlation, read before `req` moves into
    // `next.call` below. See `auth::unverified_sub`.
    let sub = req
        .headers()
        .get(poem::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(auth::unverified_sub);

    // Buffer the body so it can be logged, then hand the same bytes back to
    // the real handler — nothing downstream notices. Only for text/JSON
    // bodies: uploads go straight to S3 via presigned URLs, never through
    // this API, so there's no large/binary request body to worry about here.
    let is_text_body = req
        .content_type()
        .is_some_and(|ct| ct.starts_with("application/json") || ct.starts_with("text/"));
    let body = if is_text_body {
        match req.take_body().into_bytes().await {
            Ok(bytes) => {
                req.set_body(bytes.clone());
                Some(String::from_utf8_lossy(&bytes).into_owned())
            }
            Err(_) => None,
        }
    } else {
        None
    };
    let body = body.map(|b| {
        if b.chars().count() > MAX_LOGGED_BODY_CHARS {
            b.chars().take(MAX_LOGGED_BODY_CHARS).collect::<String>() + "...(truncated)"
        } else {
            b
        }
    });

    let start = Instant::now();

    let (status, error, result) = match next.call(req).await {
        Ok(resp) => {
            let resp = resp.into_response();
            (resp.status(), None, Ok(resp))
        }
        Err(err) => {
            let message = err.to_string();
            (err.status(), Some(message), Err(err))
        }
    };

    let elapsed = start.elapsed();
    log_request(
        &method,
        &uri,
        status,
        elapsed,
        sub.as_deref(),
        body.as_deref(),
        error.as_deref(),
    );

    // Record request count + latency on the global meter. Attributes are kept to
    // bounded-cardinality dimensions only (see RequestMetrics).
    let attrs = [
        KeyValue::new("http.request.method", method),
        KeyValue::new("http.response.status_code", status.as_u16() as i64),
    ];
    let metrics = RequestMetrics::global();
    metrics.count.add(1, &attrs);
    metrics.duration.record(elapsed.as_secs_f64(), &attrs);

    result
}
