/// Assert a client call failed with a specific HTTP status.
pub(crate) fn assert_status<T, E: std::fmt::Debug>(
    response: Result<T, openapi::apis::Error<E>>,
    expected: reqwest::StatusCode,
) {
    match response {
        Ok(_) => panic!("expected {expected}, got success"),
        Err(openapi::apis::Error::ResponseError(rc)) => {
            assert_eq!(rc.status, expected, "unexpected status");
        }
        Err(e) => panic!("expected {expected} response error, got: {e:?}"),
    }
}

/// Assert a client call failed with a status AND that the response body contains
/// `expected_content` (the human-readable validation message). Verifies we get
/// the *specific* rejection we expect, not just any error of that status.
pub(crate) fn assert_status_with_content<T, E: std::fmt::Debug>(
    response: Result<T, openapi::apis::Error<E>>,
    expected: reqwest::StatusCode,
    expected_content: &str,
) {
    match response {
        Ok(_) => panic!("expected {expected} ({expected_content}), got success"),
        Err(openapi::apis::Error::ResponseError(rc)) => {
            assert_eq!(rc.status, expected, "unexpected status");
            assert!(
                rc.content.contains(expected_content),
                "expected body to contain {expected_content:?}, got: {:?}",
                rc.content
            );
        }
        Err(e) => panic!("expected {expected} response error, got: {e:?}"),
    }
}

pub(crate) fn assert_not_found<T, E: std::fmt::Debug>(
    response: Result<T, openapi::apis::Error<E>>,
) {
    assert_status(response, reqwest::StatusCode::NOT_FOUND);
}

pub(crate) fn assert_forbidden<T, E: std::fmt::Debug>(
    response: Result<T, openapi::apis::Error<E>>,
) {
    assert_status(response, reqwest::StatusCode::FORBIDDEN);
}

pub(crate) fn assert_bad_request<T, E: std::fmt::Debug>(
    response: Result<T, openapi::apis::Error<E>>,
) {
    assert_status(response, reqwest::StatusCode::BAD_REQUEST);
}

/// Poll `f` until it returns `Some(v)` or the timeout elapses, then return `v`.
/// For async pipeline effects (search indexing, notification generation) that
/// are eventually consistent: the write commits synchronously, but the stream →
/// SQS → worker → OpenSearch/notification path lands afterwards.
pub(crate) async fn eventually<T, F, Fut>(what: &str, f: F) -> T
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    // ~60s total: async fan-out via SQS long-poll + worker processing can take a
    // few seconds, and the accept saga chains several Temporal activities, which
    // can take tens of seconds when the whole suite fires at once; generous so CI
    // isn't flaky, bounded so a broken pipeline fails rather than hangs.
    const ATTEMPTS: u32 = 60;
    for attempt in 1..=ATTEMPTS {
        if let Some(v) = f().await {
            return v;
        }
        if attempt < ATTEMPTS {
            tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
        }
    }
    panic!("timed out after {ATTEMPTS}s waiting for: {what}");
}
