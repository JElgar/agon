//! DynamoDB Local transaction tests. See common::local_env for setup.
mod common;

use agon_services_core::dao::{
    DaoError,
    records::{
        ConfirmedScoreRecord, MatchPlayerRecord, MatchRecord, ScoreRecord,
        TournamentEntryAudienceRecord, TournamentRecord,
    },
    tournament_ops::RoundConversion,
};
use common::{TestEnv, local_env};
use serde_json::json;

fn tournament() -> TournamentRecord {
    serde_json::from_value(json!({
        "id": format!("rotation_{}",rand::random::<u64>()),
        "created_by_user_id":"owner", "name":"Rotation", "match_type":"tennis",
        "status":"in_progress", "format":"rotating", "entry_audience":"players",
        "min_teams":2, "frequency":"weekly", "weekday":1,
        "first_round_starts_at":"2026-12-01T12:00:00Z",
        "seeding":"random", "created_at":"2026-12-01T12:00:00Z", "next_round":0
    }))
    .unwrap()
}

fn fresh_match() -> MatchRecord {
    serde_json::from_value(json!({
        "id":format!("round_{}",rand::random::<u64>()),
        "name":"Round", "description":"", "match_type":"tennis", "status":"in_progress",
        "starts_at":"2026-12-01T12:00:00Z", "sides":{}, "created_at":"2026-12-01T12:00:00Z"
    }))
    .unwrap()
}

fn conversion(source: &MatchRecord) -> RoundConversion<'_> {
    RoundConversion {
        source,
        score: ConfirmedScoreRecord {
            score: ScoreRecord::Simple {
                entries: Default::default(),
            },
            winner_side_id: None,
        },
        added_by: "owner",
    }
}

fn guest(id: &str) -> MatchPlayerRecord {
    serde_json::from_value(json!({"player_id":id,"display_name":id})).unwrap()
}

#[tokio::test]
async fn competing_direct_rounds_cannot_claim_the_same_number() {
    let Some(TestEnv { dao, .. }) = local_env().await else {
        return;
    };
    let t = tournament();
    dao.create_tournament(&t).await.unwrap();
    let (mut a, mut b) = (fresh_match(), fresh_match());
    let (left, right) = tokio::join!(
        dao.create_rotating_round(t.clone(), &mut a, &[], None),
        dao.create_rotating_round(t.clone(), &mut b, &[], None),
    );
    let loser = match (left, right) {
        (Ok(()), Err(DaoError::Conflict(_))) => &mut b,
        (Err(DaoError::Conflict(_)), Ok(())) => &mut a,
        pair => panic!("expected one winner, got {pair:?}"),
    };
    assert!(dao.get_match(&loser.id).await.unwrap().is_none());
    let current = dao.get_tournament(&t.id).await.unwrap().unwrap();
    assert_eq!(current.next_round, 1);
    dao.create_rotating_round(current, loser, &[], None)
        .await
        .unwrap();
    assert_eq!(loser.tournament_round.as_ref().unwrap().round, 1);
}

#[tokio::test]
async fn concurrent_first_conversions_leave_no_orphaned_tournament_match_or_pool() {
    let Some(TestEnv { dao, .. }) = local_env().await else {
        return;
    };
    let source = fresh_match();
    let players = [guest("one"), guest("two")];
    dao.create_match(&source, &players).await.unwrap();
    let (t1, t2) = (tournament(), tournament());
    let (mut a, mut b) = (fresh_match(), fresh_match());
    let (left, right) = tokio::join!(
        dao.create_rotating_round(t1.clone(), &mut a, &players, Some(conversion(&source))),
        dao.create_rotating_round(t2.clone(), &mut b, &players, Some(conversion(&source))),
    );
    let (winner, loser, orphan) = match (left, right) {
        (Ok(()), Err(DaoError::Conflict(_))) => (t1, t2, b),
        (Err(DaoError::Conflict(_)), Ok(())) => (t2, t1, a),
        pair => panic!("expected one conversion, got {pair:?}"),
    };
    assert!(dao.get_match(&orphan.id).await.unwrap().is_none());
    assert!(dao.get_tournament(&loser.id).await.unwrap().is_none());
    assert!(
        dao.list_tournament_entries(&loser.id, None, 10)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let saved = dao.get_tournament(&winner.id).await.unwrap().unwrap();
    assert_eq!((saved.next_round, saved.entry_count), (2, 2));
    let original = dao.get_match(&source.id).await.unwrap().unwrap().match_;
    assert_eq!(original.status, "completed");
    assert_eq!(original.tournament_id, Some(winner.id));
}

#[tokio::test]
async fn oversized_transaction_fails_before_creating_any_rows() {
    let Some(TestEnv { dao, .. }) = local_env().await else {
        return;
    };
    let t = tournament();
    let source = fresh_match();
    let mut next = fresh_match();
    let players: Vec<_> = (0..49).map(|i| guest(&format!("guest{i}"))).collect();
    dao.create_match(&source, &players).await.unwrap();
    // 49 player rows + 49 entries + source, next match and tournament.
    let result = dao
        .create_rotating_round(t.clone(), &mut next, &players, Some(conversion(&source)))
        .await;
    assert!(matches!(result, Err(DaoError::Conflict(msg)) if msg.contains("too large")));
    assert!(dao.get_tournament(&t.id).await.unwrap().is_none());
    assert!(dao.get_match(&next.id).await.unwrap().is_none());
    assert_eq!(
        dao.get_match(&source.id)
            .await
            .unwrap()
            .unwrap()
            .match_
            .status,
        "in_progress"
    );
}

#[tokio::test]
async fn stale_conversion_cannot_overfill_the_pool_or_consume_a_round() {
    let Some(TestEnv { dao, .. }) = local_env().await else {
        return;
    };
    let mut t = tournament();
    t.max_teams = Some(2);
    dao.create_tournament(&t).await.unwrap();
    let mut source = fresh_match();
    let players = [guest("one"), guest("two")];
    dao.create_rotating_round(t.clone(), &mut source, &players, None)
        .await
        .unwrap();
    let stale = dao.get_tournament(&t.id).await.unwrap().unwrap();
    // A separate organiser adds a player after the conversion reads the pool size.
    let entry = |id: &str| {
        serde_json::from_value(json!({
            "tournament_id": t.id, "entrant_id": id, "status": "accepted",
            "added_by_user_id":"owner", "created_at": t.created_at
        }))
        .unwrap()
    };
    dao.create_tournament_entry(&entry("other"), TournamentEntryAudienceRecord::Players)
        .await
        .unwrap();
    let mut next = fresh_match();
    let result = dao
        .create_rotating_round(stale, &mut next, &players, Some(conversion(&source)))
        .await;
    assert!(matches!(result, Err(DaoError::Conflict(_))));
    assert!(dao.get_match(&next.id).await.unwrap().is_none());
    let saved = dao.get_tournament(&t.id).await.unwrap().unwrap();
    assert_eq!((saved.next_round, saved.entry_count), (1, 1));
    assert_eq!(
        dao.get_match(&source.id)
            .await
            .unwrap()
            .unwrap()
            .match_
            .status,
        "in_progress"
    );
    assert_eq!(
        dao.list_tournament_entries(&t.id, None, 10)
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    dao.create_tournament_entry(&entry("last"), TournamentEntryAudienceRecord::Players)
        .await
        .unwrap();
    assert!(matches!(
        dao.create_tournament_entry(&entry("overflow"), TournamentEntryAudienceRecord::Players)
            .await,
        Err(DaoError::Conflict(_))
    ));
}

#[tokio::test]
async fn pending_request_does_not_reserve_a_place_and_late_approval_cannot_overfill() {
    let Some(TestEnv { dao, .. }) = local_env().await else {
        return;
    };
    let mut t = tournament();
    t.max_teams = Some(2);
    dao.create_tournament(&t).await.unwrap();
    let request = serde_json::from_value(json!({
        "tournament_id": t.id, "entrant_id": "waiting", "status": "requested",
        "added_by_user_id": "waiting", "created_at": t.created_at
    }))
    .unwrap();
    dao.create_tournament_entry(&request, TournamentEntryAudienceRecord::Players)
        .await
        .unwrap();
    let mut source = fresh_match();
    let players = [guest("one"), guest("two")];
    dao.create_rotating_round(t.clone(), &mut source, &players, None)
        .await
        .unwrap();
    let current = dao.get_tournament(&t.id).await.unwrap().unwrap();
    assert_eq!(current.entry_count, 0);
    dao.create_rotating_round(
        current,
        &mut fresh_match(),
        &players,
        Some(conversion(&source)),
    )
    .await
    .unwrap();

    // Simulate approval reaching the transaction after conversion took the last place.
    assert!(matches!(
        dao.approve_tournament_entry(&t.id, "waiting").await,
        Err(DaoError::Conflict(_))
    ));
    let pending = dao
        .get_tournament_entry(&t.id, "waiting")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.status, "requested");
    let saved = dao.get_tournament(&t.id).await.unwrap().unwrap();
    assert_eq!((saved.entry_count, saved.next_round), (2, 2));
}
