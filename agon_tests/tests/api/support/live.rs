use crate::support::matches::{create_match_input, iso_offset_hours};
use openapi::apis::configuration::Configuration;
use openapi::models;

// ---------------------------------------------------------------------------
// Netball live scoring — both of netball's two live-scoring methods
// (event-by-event, quarter-only) fold through the same `NetballLiveEvent`
// vocabulary, so both are exercised here against the real service.
//
// The append call is made with raw JSON over `reqwest` rather than the
// generated client: the generated Rust model for a *sport* union nested
// around a *kind* union (`LiveEventInput` -> `NetballLiveEvent`/
// `FootballLiveEvent`/...) flattens incorrectly (a pre-existing
// openapi-generator limitation that predates netball and affects football's
// Goal/Card/Substitution/Period kinds too — see `docs/openapi-client.md`),
// so its `kind` enum only ever contains one variant instead of all of them.
// Reading the result back is unaffected — `GET /matches/:id/score` returns
// `Score`, which embeds goals/fouls as plain (non-nested-union) structs — so
// that leg of each test still goes through the typed client.
// ---------------------------------------------------------------------------

/// A netball match between two invited users, scheduled in the future (no
/// create-time score) so live events can be appended afterward. The owner is
/// assigned to side "a" so they're a participant and can record events.
pub(crate) fn netball_match_input(invited_user_id: &str) -> models::CreateMatchInput {
    let mut input = create_match_input(invited_user_id);
    input.match_type = models::MatchType::Netball;
    input.creator_side_client_id = Some("a".to_string());
    input
}

pub(crate) fn netball_goal_event_json(side_id: &str, two_points: bool) -> serde_json::Value {
    serde_json::json!({
        "sport": "Netball",
        "kind": "Goal",
        "side_id": side_id,
        "two_points": two_points,
    })
}

pub(crate) fn netball_foul_event_json(side_id: &str) -> serde_json::Value {
    serde_json::json!({
        "sport": "Netball",
        "kind": "Foul",
        "side_id": side_id,
        "foul_kind": "contact",
    })
}

/// POST `/matches/:id/live/events` with raw JSON events (see this section's
/// doc comment for why), returning the parsed `LiveScoreSnapshot`.
pub(crate) async fn append_live_events_raw(
    config: &Configuration,
    match_id: &str,
    expected_last_seq: i32,
    events: Vec<serde_json::Value>,
) -> models::LiveScoreSnapshot {
    let inputs = events
        .into_iter()
        .map(|event| serde_json::json!({ "occurred_at": iso_offset_hours(0), "event": event }))
        .collect();
    append_live_inputs_raw(config, match_id, expected_last_seq, inputs).await
}

/// [`append_live_events_raw`], for a test that sets more than the event
/// itself: each input is a whole `NewLiveEventInput`.
pub(crate) async fn append_live_inputs_raw(
    config: &Configuration,
    match_id: &str,
    expected_last_seq: i32,
    inputs: Vec<serde_json::Value>,
) -> models::LiveScoreSnapshot {
    let body = serde_json::json!({
        "expected_last_seq": expected_last_seq,
        "events": inputs,
    });
    let res = reqwest::Client::new()
        .post(format!(
            "{}/matches/{match_id}/live/events",
            config.base_path
        ))
        .bearer_auth(
            config
                .bearer_access_token
                .as_ref()
                .expect("config has a bearer token"),
        )
        .json(&body)
        .send()
        .await
        .expect("send append request");
    assert!(
        res.status().is_success(),
        "append live events failed: {} {}",
        res.status(),
        res.text().await.unwrap_or_default()
    );
    res.json().await.expect("parse LiveScoreSnapshot")
}

// ---------------------------------------------------------------------------
// Result editor / live scoring integration — a manually submitted `score`
// (the general "add/edit result" editor, `MatchResultEditor`) is held to the
// same live-derived cross-check as finishing the live-scored game from its
// own screen (`LiveScoringPage`'s `finishMatch`), whether or not the
// submission is the one that completes the match. Regression coverage for a
// bug where a score submitted while live scoring was still under way
// (`in_progress`, no `status` in the request) slipped past the check
// entirely — because it only fired when the request explicitly completed the
// match — and silently displaced the live-scored detail instead of finishing
// it (see `update_match`'s doc comment on the check, and `override_live_score`
// on `UpdateMatchInput`).
// ---------------------------------------------------------------------------

/// A football match between two invited users, scheduled in the future (no
/// create-time score) so live events can be appended afterward. The owner is
/// assigned to side "a" so they're a participant and can record events.
pub(crate) fn football_match_input(invited_user_id: &str) -> models::CreateMatchInput {
    let mut input = create_match_input(invited_user_id);
    input.match_type = models::MatchType::Football;
    input.creator_side_client_id = Some("a".to_string());
    input
}

// ---------------------------------------------------------------------------
// Wearable metrics (heart rate, distance, GPS) posted by a player's watch.
// Raw JSON throughout: the bodies are unions, which the generated client
// doesn't model usefully.
// ---------------------------------------------------------------------------

pub(crate) fn bearer(config: &Configuration) -> &str {
    config
        .bearer_access_token
        .as_ref()
        .expect("config has a bearer token")
}
