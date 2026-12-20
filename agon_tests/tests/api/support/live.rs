use crate::support::matches::{create_match_input, iso_offset_hours};
use agon_client::Client;
use agon_client::models;

// ---------------------------------------------------------------------------
// Netball live scoring — both of netball's two live-scoring methods
// (event-by-event, quarter-only) fold through the same `NetballLiveEvent`
// vocabulary, so both are exercised here against the real service.
//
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

pub(crate) async fn append_live_events(
    config: &Client,
    match_id: &str,
    expected_last_seq: u32,
    events: Vec<serde_json::Value>,
) -> models::LiveScoreSnapshot {
    let events = events
        .into_iter()
        .map(|event| models::NewLiveEventInput {
            occurred_at: iso_offset_hours(0),
            event: serde_json::from_value(event).expect("typed live event fixture"),
        })
        .collect();
    config
        .append(match_id, expected_last_seq, events)
        .await
        .expect("append live events")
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
