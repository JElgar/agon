use crate::support::assertions::{assert_not_found, assert_status, assert_status_with_content};
use crate::support::auth::new_user;
use crate::support::live::{
    append_live_events_raw, football_match_input, netball_foul_event_json, netball_goal_event_json,
    netball_match_input,
};
use crate::support::matches::{accept_match_invitation, create_match_input, iso_offset_hours};
use openapi::apis::configuration::Configuration;
use openapi::apis::default_api::*;
use openapi::models;

// ---------------------------------------------------------------------------
// Undo (`DELETE /matches/:id/live/events/:seq`) — restricted to the log's
// current tip. Exercised against netball's event vocabulary since the
// underlying append/delete/seq machinery under test is shared by every sport
// (see `Dao::append_live_events`/`delete_live_event`); nothing here is
// netball-specific.
// ---------------------------------------------------------------------------

/// Regression test for the bug where a UI client seeded its append token
/// (`expected_last_seq`) from the physical event log's own max seq — fine
/// before any undo, but permanently wrong after one, since undoing bumps the
/// real `live_seq` counter past the deleted event without leaving a matching
/// physical item behind (see `Dao::delete_live_event`'s doc comment). In the
/// app this showed up as: undo an event, refresh the page (throwing away the
/// in-session cache that had been seeded correctly from the undo's own
/// response), and every append from then on 409s forever. `GET
/// /matches/:id/live/seq` exists precisely so a fresh client has a correct
/// value to seed from instead of falling back to the event log.
#[tokio::test]
async fn live_seq_endpoint_reflects_the_real_counter_not_the_physical_log_max() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();

    // No events yet — the counter is 0.
    let seq = matches_match_id_live_seq_get(&owner_config, &created.id)
        .await
        .expect("get live seq");
    assert_eq!(seq.last_seq, 0);

    append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![
            netball_goal_event_json(&side_a, false),
            netball_goal_event_json(&side_a, false),
        ],
    )
    .await;

    let seq = matches_match_id_live_seq_get(&owner_config, &created.id)
        .await
        .expect("get live seq");
    assert_eq!(seq.last_seq, 2);

    // Undo the tip — the physical log's own max seq drops to 1, but the real
    // counter is 3 (bumped past the deleted event). This endpoint must
    // report the counter, not the physical max.
    matches_match_id_live_events_seq_delete(&owner_config, &created.id, 2)
        .await
        .expect("undo the second goal");

    let page = matches_match_id_live_events_get(&owner_config, &created.id, None, None)
        .await
        .expect("list live events");
    let physical_max = page.items.iter().map(|e| e.seq).max().unwrap_or(0);
    assert_eq!(physical_max, 1, "physical log's own max seq after the undo");

    let seq = matches_match_id_live_seq_get(&owner_config, &created.id)
        .await
        .expect("get live seq");
    assert_eq!(
        seq.last_seq, 3,
        "the real counter, not the physical log's max seq (1)"
    );

    // And it's exactly the value the very next append needs as
    // expected_last_seq — the point of the whole endpoint.
    let after_append = append_live_events_raw(
        &owner_config,
        &created.id,
        seq.last_seq,
        vec![netball_goal_event_json(&side_a, false)],
    )
    .await;
    assert_eq!(after_append.last_seq, 4);
}

/// Recording and undoing live events are both match-admin actions, same tier
/// as `PATCH /matches/:id` — an accepted (Player-role) participant is
/// rejected from either, not just from editing the match's own fields.
#[tokio::test]
async fn only_a_match_admin_can_record_or_undo_live_events() {
    let (owner_config, _owner) = new_user().await;
    let (participant_config, participant) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&participant.profile.id))
        .await
        .expect("create match");
    accept_match_invitation(&participant_config, &created.id).await;
    let side_a = created.sides[0].id.clone();

    // A plain participant may not append a live event...
    let res = reqwest::Client::new()
        .post(format!(
            "{}/matches/{}/live/events",
            participant_config.base_path, created.id
        ))
        .bearer_auth(
            participant_config
                .bearer_access_token
                .as_ref()
                .expect("config has a bearer token"),
        )
        .json(&serde_json::json!({
            "expected_last_seq": 0,
            "events": [{
                "occurred_at": iso_offset_hours(0),
                "event": netball_goal_event_json(&side_a, false),
            }],
        }))
        .send()
        .await
        .expect("send append request");
    assert_eq!(res.status(), reqwest::StatusCode::FORBIDDEN);

    // ...nor undo one the admin recorded.
    append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![netball_goal_event_json(&side_a, false)],
    )
    .await;
    assert_status(
        matches_match_id_live_events_seq_delete(&participant_config, &created.id, 1).await,
        reqwest::StatusCode::FORBIDDEN,
    );
}

/// Regression test for the bug where undoing the tip event left the client
/// unable to record anything else afterward.
///
/// `delete_live_event` bumps the match's `live_seq` counter by one on every
/// undo (see that DAO method's doc comment) — so the snapshot handed back
/// from delete must report `seq + 1` as `last_seq`, the value the caller
/// then sends back as `expected_last_seq` on its very next append. Before
/// this, the endpoint instead reported one *less* than that (the deleted
/// tip's seq no longer physically present among the remaining events), so
/// every append after an undo sent a stale `expected_last_seq` that could
/// never satisfy the server's optimistic-concurrency check, and 409'd
/// forever — exactly what was reported: undo appears to succeed, then every
/// subsequent event fails to record.
#[tokio::test]
async fn undoing_the_tip_lets_scoring_continue_without_reusing_its_seq() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    // Three events: two goals for A (seq 1, 2), then a foul on B (seq 3) that
    // we'll undo.
    let snapshot = append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![
            netball_goal_event_json(&side_a, false),
            netball_goal_event_json(&side_a, true),
            netball_foul_event_json(&side_b),
        ],
    )
    .await;
    assert_eq!(snapshot.last_seq, 3);

    // Undo the tip (the foul, seq 3).
    let after_undo = matches_match_id_live_events_seq_delete(&owner_config, &created.id, 3)
        .await
        .expect("undo tip event");

    // The counter advances *past* the deleted seq (3 -> 4) rather than
    // staying put — this is the value the client caches as its next
    // `expected_last_seq`.
    assert_eq!(
        after_undo.last_seq, 4,
        "last_seq after undoing seq 3 must be the bumped counter (4)"
    );
    match *after_undo.score {
        models::Score::Netball(s) => {
            // The foul is gone from the derived score...
            assert_eq!(s.fouls.as_ref().map(Vec::len), Some(0));
            // ...but the two goals that preceded it are untouched.
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(2));
            assert_eq!(s.score.get(&side_a), Some(&3));
        }
        other => panic!("expected a netball score, got {other:?}"),
    }

    // The very next append — this is the call that used to 409 forever after
    // an undo — using the `last_seq` the delete just handed back.
    let after_append = append_live_events_raw(
        &owner_config,
        &created.id,
        after_undo.last_seq,
        vec![netball_goal_event_json(&side_b, false)],
    )
    .await;
    // The new event lands at seq 5, not the freed-up seq 3 or the burned
    // seq 4 — seq numbers are never reused once assigned, even across an
    // undo.
    assert_eq!(after_append.last_seq, 5);

    // The physical log confirms the (two-number) gap: 1, 2, 5 — seq 3
    // (deleted) and seq 4 (burned by the undo's counter bump) both stay
    // permanently absent, never reused by the new event.
    let page = matches_match_id_live_events_get(&owner_config, &created.id, None, None)
        .await
        .expect("list live events");
    let seqs: Vec<i32> = page.items.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![1, 2, 5]);

    let score = matches_match_id_score_get(&owner_config, &created.id)
        .await
        .expect("get score");
    match score {
        models::Score::Netball(s) => {
            assert_eq!(s.score.get(&side_a), Some(&3));
            assert_eq!(s.score.get(&side_b), Some(&1));
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(3));
        }
        other => panic!("expected a netball score, got {other:?}"),
    }
}

/// Only the current tip can be undone — a mid-log seq is rejected with a 400
/// rather than silently reordering the log. This check is now enforced
/// atomically inside `Dao::delete_live_event`'s transaction (against the
/// live counter at commit time) rather than as a separate read-then-check in
/// the handler, but the outward behavior is unchanged: the tip itself stays
/// intact after the rejection.
#[tokio::test]
async fn undoing_a_non_tip_event_is_rejected() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();

    let snapshot = append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![
            netball_goal_event_json(&side_a, false),
            netball_goal_event_json(&side_a, false),
        ],
    )
    .await;
    assert_eq!(snapshot.last_seq, 2);

    // seq 1 is no longer the tip (seq 2 is) — rejected.
    let response = matches_match_id_live_events_seq_delete(&owner_config, &created.id, 1).await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "only the most recently recorded event can be undone",
    );

    // Confirmed untouched: both goals are still there, and the tip is still 2.
    let score = matches_match_id_score_get(&owner_config, &created.id)
        .await
        .expect("get score");
    match score {
        models::Score::Netball(s) => assert_eq!(s.goals.as_ref().map(Vec::len), Some(2)),
        other => panic!("expected a netball score, got {other:?}"),
    }
}

/// Retrying an undo with the *same, now-stale* seq 400s just like any other
/// non-tip delete: the counter has already moved past it (see the previous
/// test's sibling scenario), so a second call with that same number no
/// longer matches the current tip.
#[tokio::test]
async fn retrying_an_undo_with_the_same_seq_is_rejected_as_non_tip() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();

    append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![netball_goal_event_json(&side_a, false)],
    )
    .await;

    matches_match_id_live_events_seq_delete(&owner_config, &created.id, 1)
        .await
        .expect("undo the only event");

    // seq 1 was the tip a moment ago, but the counter has since bumped to 2
    // (see `undoing_the_tip_lets_scoring_continue_without_reusing_its_seq`)
    // — a repeat call with the same stale seq is exactly the "not the tip
    // anymore" case, same as a genuinely non-tip seq.
    let response = matches_match_id_live_events_seq_delete(&owner_config, &created.id, 1).await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "only the most recently recorded event can be undone",
    );
}

/// Undoing *the counter's current value* when nothing physically lives
/// there — the realistic "hit undo twice in a row" case, since a client
/// caches the server's returned (bumped) `last_seq` as its next tip and
/// would retry against that, not the original seq. The tip check passes
/// (it genuinely is the current counter value), but there's nothing left to
/// delete: `live_seq` having advanced past the log's last real event
/// doesn't mean a real event lives at that new number.
#[tokio::test]
async fn undoing_the_bumped_tip_with_nothing_left_to_delete_is_not_found() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();

    append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![netball_goal_event_json(&side_a, false)],
    )
    .await;

    let after_undo = matches_match_id_live_events_seq_delete(&owner_config, &created.id, 1)
        .await
        .expect("undo the only event");
    assert_eq!(after_undo.last_seq, 2);

    // A client would cache `2` (the response above) as its next tip and
    // retry undo against that, exactly like this.
    let response =
        matches_match_id_live_events_seq_delete(&owner_config, &created.id, after_undo.last_seq)
            .await;
    assert_not_found(response);
}

/// Recording a match's first live event auto-promotes it `scheduled ->
/// in_progress` (`append_live_events`'s own auto-promotion). Undoing that
/// same event — leaving the log empty again — should reverse it: a match
/// that never really started shouldn't linger "live" forever just because
/// someone tapped an event and then immediately corrected it.
#[tokio::test]
async fn undoing_a_matchs_only_live_event_takes_it_out_of_in_progress() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    assert!(matches!(created.status, models::MatchStatus::Scheduled));
    let side_a = created.sides[0].id.clone();

    append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![netball_goal_event_json(&side_a, false)],
    )
    .await;

    let mid_scoring = matches_match_id_get(&owner_config, &created.id)
        .await
        .expect("get match");
    assert!(matches!(
        mid_scoring.status,
        models::MatchStatus::InProgress
    ));

    matches_match_id_live_events_seq_delete(&owner_config, &created.id, 1)
        .await
        .expect("undo the only event");

    let after_undo = matches_match_id_get(&owner_config, &created.id)
        .await
        .expect("get match");
    assert!(
        matches!(after_undo.status, models::MatchStatus::Scheduled),
        "match should fall back to scheduled once its only live event is undone, got {:?}",
        after_undo.status
    );
}

/// Two, then three, successful undos in a row — each one targeting the log's
/// *real* physical tip at that point (2, then 1), not the previous undo's
/// bumped `last_seq`. This is the scenario the UI's `useUndoTargetSeq` split
/// exists for (see that hook's doc comment): every undo advances `live_seq`
/// by one past the deleted event, so consecutive undos land on a strictly
/// increasing sequence of `last_seq` values (4, then 5, then 6) even while
/// the *targets* count down (3, then 2, then 1). Confirms the derived score
/// and physical log both end up completely empty once every event has been
/// undone, not just "missing the most recent one" — and, the actual point
/// of the original bug report this whole chain of fixes started from,
/// confirms scoring can still continue afterward: one final append,
/// `expected_last_seq` all the way down at the fully-undone counter value.
#[tokio::test]
async fn undoing_multiple_times_in_a_row_removes_each_real_tip_in_turn() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    // Three events: two goals for A (seq 1, 2), then a foul on B (seq 3).
    let snapshot = append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![
            netball_goal_event_json(&side_a, false),
            netball_goal_event_json(&side_a, false),
            netball_foul_event_json(&side_b),
        ],
    )
    .await;
    assert_eq!(snapshot.last_seq, 3);

    // Undo #1: the foul (seq 3, the real tip). Counter bumps 3 -> 4.
    let after_first = matches_match_id_live_events_seq_delete(&owner_config, &created.id, 3)
        .await
        .expect("undo the foul");
    assert_eq!(after_first.last_seq, 4);
    match *after_first.score {
        models::Score::Netball(s) => {
            assert_eq!(s.fouls.as_ref().map(Vec::len), Some(0));
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(2));
        }
        other => panic!("expected a netball score, got {other:?}"),
    }

    // Undo #2: the real tip is now seq 2 (the second goal) — NOT
    // `after_first.last_seq` (4), which is the bumped, phantom counter. A
    // client sending 4 here would 404 (see the previous test); the real
    // target is 2.
    let after_second = matches_match_id_live_events_seq_delete(&owner_config, &created.id, 2)
        .await
        .expect("undo the second goal");
    // The counter keeps climbing (3 -> 4 was undo #1's bump; this one bumps
    // 4 -> 5)... but note the *target* seq (2) is nowhere near the counter
    // (5): `live_seq` tracks "how many mutations have ever happened", not
    // "how many events currently exist".
    assert_eq!(after_second.last_seq, 5);
    match *after_second.score {
        models::Score::Netball(s) => {
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(1));
            assert_eq!(s.score.get(&side_a), Some(&1));
        }
        other => panic!("expected a netball score, got {other:?}"),
    }

    // Undo #3: the real tip is now seq 1 (the first, and last remaining,
    // goal) — the log goes fully empty. The counter keeps climbing the same
    // way it did for undo #2 (5 -> 6), even though there's nothing left to
    // undo afterward — `live_seq` never resets just because the log is
    // momentarily empty.
    let after_third = matches_match_id_live_events_seq_delete(&owner_config, &created.id, 1)
        .await
        .expect("undo the first goal");
    assert_eq!(after_third.last_seq, 6);
    match *after_third.score {
        models::Score::Netball(s) => {
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(0));
            assert_eq!(
                s.score.get(&side_a),
                None,
                "absence means zero, same as never scored"
            );
            assert_eq!(s.score.get(&side_b), None);
        }
        other => panic!("expected a netball score, got {other:?}"),
    }

    // Nothing physically left in the log at all.
    let page = matches_match_id_live_events_get(&owner_config, &created.id, None, None)
        .await
        .expect("list live events");
    assert!(page.items.is_empty());

    // ...and the fully-recomputed score agrees.
    let score = matches_match_id_score_get(&owner_config, &created.id)
        .await
        .expect("get score");
    match score {
        models::Score::Netball(s) => {
            assert!(s.score.is_empty());
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(0));
        }
        other => panic!("expected a netball score, got {other:?}"),
    }

    // The actual point of all this: scoring can still continue afterward.
    // `expected_last_seq` must be `after_third.last_seq` (6) — the climbed
    // counter, not 0 — even though every event ever recorded has now been
    // undone.
    let after_append = append_live_events_raw(
        &owner_config,
        &created.id,
        after_third.last_seq,
        vec![netball_goal_event_json(&side_a, false)],
    )
    .await;
    // Lands at seq 7, continuing on from the counter — not seq 1, which
    // would silently collide with the (deleted) first goal's old identity.
    assert_eq!(after_append.last_seq, 7);
    match *after_append.score {
        models::Score::Netball(s) => {
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(1));
            assert_eq!(s.score.get(&side_a), Some(&1));
        }
        other => panic!("expected a netball score, got {other:?}"),
    }
}

/// Undo, then append (log not empty — covered by
/// `undoing_the_tip_lets_scoring_continue_without_reusing_its_seq`), then
/// undo *again* — this time undoing the event that append just added. Checks
/// that a freshly-appended event becomes a correctly-deletable tip in its
/// own right, i.e. that appending after an undo doesn't leave the counter
/// and the physical log in some inconsistent state that only tolerates
/// further appends, not a subsequent real undo too.
#[tokio::test]
async fn undoing_then_appending_then_undoing_the_new_event_stays_consistent() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    // Two goals for A (seq 1, 2).
    let snapshot = append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![
            netball_goal_event_json(&side_a, false),
            netball_goal_event_json(&side_a, false),
        ],
    )
    .await;
    assert_eq!(snapshot.last_seq, 2);

    // Undo the tip (seq 2) — one goal remains (seq 1), log not empty.
    let after_undo = matches_match_id_live_events_seq_delete(&owner_config, &created.id, 2)
        .await
        .expect("undo the second goal");
    assert_eq!(after_undo.last_seq, 3);

    // Append a goal for B — lands at seq 4 (the bumped counter + 1), not
    // seq 2 (the deleted goal's old, never-reused identity).
    let after_append = append_live_events_raw(
        &owner_config,
        &created.id,
        after_undo.last_seq,
        vec![netball_goal_event_json(&side_b, false)],
    )
    .await;
    assert_eq!(after_append.last_seq, 4);
    match *after_append.score {
        models::Score::Netball(s) => {
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(2));
            assert_eq!(s.score.get(&side_a), Some(&1));
            assert_eq!(s.score.get(&side_b), Some(&1));
        }
        other => panic!("expected a netball score, got {other:?}"),
    }

    // Now undo the *newly appended* event (seq 4) — the real question this
    // test asks: does the append above leave seq 4 undoable, same as any
    // other tip?
    let after_second_undo = matches_match_id_live_events_seq_delete(&owner_config, &created.id, 4)
        .await
        .expect("undo the newly appended goal");
    assert_eq!(after_second_undo.last_seq, 5);
    match *after_second_undo.score {
        models::Score::Netball(s) => {
            // Back to just the one surviving original goal.
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(1));
            assert_eq!(s.score.get(&side_a), Some(&1));
            assert_eq!(s.score.get(&side_b), None);
        }
        other => panic!("expected a netball score, got {other:?}"),
    }

    // The physical log agrees: only seq 1 (the first goal) survives all of
    // this — 2 and 4 were both undone, 3 was never a real event (just a
    // burned counter value).
    let page = matches_match_id_live_events_get(&owner_config, &created.id, None, None)
        .await
        .expect("list live events");
    let seqs: Vec<i32> = page.items.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![1]);
}

/// Records `events` one at a time, then undoes them all from the end. Each
/// undo must give back the score the match had before that event.
async fn assert_undo_restores_each_score(
    config: &Configuration,
    match_id: &str,
    events: Vec<serde_json::Value>,
) {
    let mut scores = Vec::new();
    let mut last_seq = 0;
    for event in events {
        let snapshot = append_live_events_raw(config, match_id, last_seq, vec![event]).await;
        last_seq = snapshot.last_seq;
        scores.push(*snapshot.score);
    }

    // Seqs are 1, 2, 3 and so on until the first undo.
    for seq in (2..=scores.len()).rev() {
        let undone = matches_match_id_live_events_seq_delete(config, match_id, seq as i32)
            .await
            .expect("undo");
        assert_eq!(*undone.score, scores[seq - 2], "after undoing event {seq}");
    }
}

#[tokio::test]
async fn undo_restores_the_previous_football_score() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let created = matches_post(&owner_config, football_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let [a, b] = [&created.sides[0].id, &created.sides[1].id];
    let goal = |side: &str| {
        serde_json::json!({
            "sport": "Football", "kind": "Goal", "side_id": side,
            "own_goal": false, "penalty": false,
        })
    };
    let kick_off = serde_json::json!({
        "sport": "Football", "kind": "Period", "period": "kick_off",
    });
    let kick = serde_json::json!({
        "sport": "Football", "kind": "PenaltyShootoutKick", "side_id": b, "scored": true,
    });

    assert_undo_restores_each_score(
        &owner_config,
        &created.id,
        vec![kick_off, goal(a), goal(b), goal(a), kick],
    )
    .await;
}

#[tokio::test]
async fn undo_restores_the_previous_badminton_score_and_server() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let mut input = create_match_input(&invitee.profile.id);
    input.match_type = models::MatchType::Badminton;
    input.creator_side_client_id = Some("a".to_string());
    let created = matches_post(&owner_config, input)
        .await
        .expect("create match");
    let [a, b] = [&created.sides[0].id, &created.sides[1].id];
    let point = |side: &str, server: &str| {
        serde_json::json!({
            "sport": "Badminton", "kind": "Point",
            "side_id": side, "server_side_id": server,
        })
    };

    // Past the end of the first game, with `b` serving first in the second.
    let mut events = vec![point(b, a)];
    events.push(point(a, b));
    events.extend((0..20).map(|_| point(a, a)));
    events.push(point(a, b));
    events.push(point(b, a));
    assert_undo_restores_each_score(&owner_config, &created.id, events).await;
}

#[tokio::test]
async fn undo_restores_the_previous_padel_score() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let mut input = create_match_input(&invitee.profile.id);
    input.match_type = models::MatchType::Padel;
    input.creator_side_client_id = Some("a".to_string());
    let created = matches_post(&owner_config, input)
        .await
        .expect("create match");
    let [a, b] = [&created.sides[0].id, &created.sides[1].id];
    let point = |side: &str| {
        serde_json::json!({
            "sport": "Padel", "kind": "Point", "side_id": side,
        })
    };
    let fault = serde_json::json!({
        "sport": "Padel", "kind": "Fault", "side_id": a,
    });

    // A game to `a`, with a golden point, then into the next.
    let mut events: Vec<_> = [a, b, a, b, a, b, a].map(|side| point(side)).into();
    events.push(fault);
    events.push(point(b));
    assert_undo_restores_each_score(&owner_config, &created.id, events).await;
}
