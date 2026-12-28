use crate::access::{AuthSchema, DeviceTouchCache, require_all, require_uid, require_uid_scoped};
use crate::hydrate::hydrate_score_players;
use crate::live_score::{
    AppendLiveEventsInput, LiveEvent, LiveEventInput, LiveScoreSnapshot, NewLiveEventInput,
};
use crate::mapping;
use crate::mapping::{
    apply_new_live_events, dao_internal, derive_live_score, live_event_from_record,
    match_score_from_record, match_score_to_record, new_live_event_to_dao, revert_live_event,
};
use crate::models::{ErrorMessage, Score};
use crate::pagination::page_limit;
use crate::permissions::caller_is_match_admin;
use crate::util::now_iso;
use agon_core::scope::Scope;
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, Object, OpenApi};
use tracing::{error, info};

#[derive(ApiResponse)]
pub(crate) enum GetMatchScoreResponse {
    #[oai(status = 200)]
    Score(Json<Score>),

    /// The match exists but has no score recorded. See `ErrorMessage`'s
    /// doc comment on why this is JSON, not the `PlainText` every other
    /// 404 in this file uses.
    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
enum AppendLiveEventsResponse {
    #[oai(status = 200)]
    Ok(Json<LiveScoreSnapshot>),

    /// See `ErrorMessage`'s doc comment on why every error variant on
    /// this response is JSON, not the `PlainText` most others in this
    /// file use — this is the endpoint whose masked `Conflict` (below)
    /// was actually observed breaking the watch app on a real device.
    #[oai(status = 400)]
    ValidationError(Json<ErrorMessage>),

    /// Only a participant may record live events for a match.
    #[oai(status = 403)]
    Forbidden(Json<ErrorMessage>),

    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),

    /// `expected_last_seq` doesn't match the match's current log tip —
    /// another device advanced it, or this is a stale retry. The caller
    /// should re-fetch the log/state and reconcile before retrying.
    #[oai(status = 409)]
    Conflict(Json<ErrorMessage>),
}

/// One page of a match's live event log, oldest first. `next_cursor` absent
/// => end.
#[derive(Object)]
pub(crate) struct LiveEventPage {
    items: Vec<LiveEvent>,
    next_cursor: Option<String>,
}

/// The match's current live-scoring counter — `GET
/// /matches/:match_id/live/seq`. A client with no cached mutation response
/// to seed `expected_last_seq` from (a fresh page load, a different device)
/// needs this: the physical event log's own max seq (`GET
/// /matches/:match_id/live/events`) is *not* a safe substitute once any
/// event has ever been undone — it permanently understates the true
/// counter from that point on (see `Dao::delete_live_event`'s doc comment).
#[derive(Object)]
struct LiveSeq {
    last_seq: u32,
}

#[derive(ApiResponse)]
enum GetLiveSeqResponse {
    #[oai(status = 200)]
    Ok(Json<LiveSeq>),

    /// See `ErrorMessage`'s doc comment on why this is JSON, not the
    /// `PlainText` every other 404 in this file uses.
    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
pub(crate) enum ListLiveEventsResponse {
    #[oai(status = 200)]
    Events(Json<LiveEventPage>),

    /// See `ErrorMessage`'s doc comment on why this is JSON, not the
    /// `PlainText` every other 404 in this file uses — the watch app's
    /// own undo feature now depends on this endpoint (see
    /// `docs/garmin-live-scoring.md`), same as the six it already called.
    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
enum DeleteLiveEventResponse {
    /// Deleted; the returned state has already been recomputed without it.
    #[oai(status = 200)]
    Ok(Json<LiveScoreSnapshot>),

    /// See `ErrorMessage`'s doc comment on why every error variant on
    /// this response is JSON — this is scoped the same way as
    /// `AppendLiveEventsResponse` (`Scope::LiveScoring`), even though no
    /// current client (the watch app included) calls it yet.
    #[oai(status = 400)]
    ValidationError(Json<ErrorMessage>),

    /// The caller is not a match admin.
    #[oai(status = 403)]
    Forbidden(Json<ErrorMessage>),

    /// Either the match or that specific seq doesn't exist.
    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
enum AmendLiveEventResponse {
    /// Amended; the returned state has already been recomputed with the
    /// corrected content.
    #[oai(status = 200)]
    Ok(Json<LiveScoreSnapshot>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// Either the match or that specific seq doesn't exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// The score once `new_events` have been appended after `expected_last_seq`,
/// worked out before anything is written so the events and the score can be
/// saved in one transaction (`Dao::append_live_events`).
///
/// The fast path applies just the new events to the saved score, when that
/// score is caught up to exactly `expected_last_seq`. Otherwise (the match's
/// first event, or a correction landed since the last append) it folds the
/// whole log plus the new events. `None` means `sport` doesn't support live
/// scoring.
async fn score_after_append(
    dao: &dao::Dao,
    agg: &dao::match_ops::MatchAggregate,
    new_events: &[NewLiveEventInput],
    new_records: &[dao::live_score_ops::NewLiveEvent],
    expected_last_seq: u32,
) -> Result<Option<Score>> {
    let match_id = agg.match_.id.as_str();
    let format = agg.match_.format.as_ref();
    if let Some(record) = dao
        .get_match_score(match_id, &agg.match_.match_type)
        .await
        .map_err(dao_internal)?
        && record.last_seq == Some(expected_last_seq)
    {
        let mut score = match_score_from_record(&record);
        if apply_new_live_events(&mut score, new_events, format) {
            return Ok(Some(score));
        }
    }

    let mut records = dao.list_live_events(match_id).await.map_err(dao_internal)?;
    records.extend(
        new_records
            .iter()
            .enumerate()
            .map(|(i, e)| dao::records::LiveEventRecord {
                seq: expected_last_seq + 1 + i as u32,
                payload: e.payload.clone(),
                recorded_by_user_id: e.recorded_by_user_id.clone(),
                occurred_at: e.occurred_at.clone(),
                recorded_at: e.recorded_at.clone(),
            }),
    );
    Ok(live_score_from_log(agg, &records))
}

/// The score once event `seq`, the log's last, is undone, worked out before
/// the delete so the two can be saved in one transaction
/// (`Dao::delete_live_event`). `None` means the match's sport doesn't support
/// live scoring.
///
/// The fast path takes the event back off the saved score. Where the sport
/// can't do that, it folds the rest of the log.
async fn score_after_undo(
    dao: &dao::Dao,
    agg: &dao::match_ops::MatchAggregate,
    seq: u32,
) -> Result<Option<Score>> {
    if let Some(score) = reverted_score(dao, agg, seq).await? {
        return Ok(Some(score));
    }
    let mut records = dao
        .list_live_events(&agg.match_.id)
        .await
        .map_err(dao_internal)?;
    records.retain(|e| e.seq != seq);
    Ok(live_score_from_log(agg, &records))
}

/// The saved score with event `seq` taken back off it. `None` if the saved
/// score isn't caught up with the log, `seq` isn't the last event, or the
/// sport can't reverse it.
async fn reverted_score(
    dao: &dao::Dao,
    agg: &dao::match_ops::MatchAggregate,
    seq: u32,
) -> Result<Option<Score>> {
    let match_id = agg.match_.id.as_str();
    let Some(record) = dao
        .get_match_score(match_id, &agg.match_.match_type)
        .await
        .map_err(dao_internal)?
        .filter(|record| record.last_seq == Some(agg.match_.live_seq))
    else {
        return Ok(None);
    };
    let latest = dao
        .list_latest_live_events(match_id, 2)
        .await
        .map_err(dao_internal)?;
    let Some(last) = latest.first().filter(|e| e.seq == seq) else {
        return Ok(None);
    };
    let side_ids: Vec<_> = agg.sides.iter().map(|s| s.side_id.clone()).collect();
    let mut score = match_score_from_record(&record);
    let reverted = revert_live_event(
        &mut score,
        last,
        latest.get(1),
        agg.match_.format.as_ref(),
        &side_ids,
    );
    Ok(reverted.then_some(score))
}

/// The score the whole event log `records` adds up to.
fn live_score_from_log(
    agg: &dao::match_ops::MatchAggregate,
    records: &[dao::records::LiveEventRecord],
) -> Option<Score> {
    let side_ids: Vec<_> = agg.sides.iter().map(|s| s.side_id.clone()).collect();
    derive_live_score(
        &agg.match_.match_type,
        records,
        agg.match_.format.as_ref(),
        &side_ids,
    )
}

/// Best-effort write of a score recovered from the event log by a read
/// (`get_match_score`). Never fails the caller's request: the score is
/// always recomputable from the log. Appends and undos save the score in
/// the same transaction as their events instead.
async fn persist_score(dao: &dao::Dao, match_id: &str, score: &Score, last_seq: Option<u32>) {
    let record = match_score_to_record(score, last_seq);
    if let Err(e) = dao.put_match_score(match_id, &record).await {
        error!("Failed to persist live-scoring record for match {match_id}: {e}");
    }
}

/// A match's current score from its persisted record, which live-scoring
/// appends and undos save in the same transaction as their events. A match
/// with events but no record (scored before that) is refolded from its log
/// and saved. A match with no events has no score.
pub(crate) async fn get_match_score(
    dao: &dao::Dao,
    match_id: String,
) -> Result<GetMatchScoreResponse> {
    info!("Getting score for match {match_id}");

    let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
        Some(a) => a,
        None => {
            return Ok(GetMatchScoreResponse::NotFound(Json(ErrorMessage {
                message: "match not found".into(),
            })));
        }
    };
    let sport = agg.match_.match_type.as_str();

    let record = dao
        .get_match_score(&match_id, sport)
        .await
        .map_err(dao_internal)?;
    let mut score = match record {
        Some(record) => match_score_from_record(&record),
        None => {
            // No persisted record — recover by folding the event log, if
            // there is one (e.g. a live-scored match whose record was
            // somehow missing). Persist the result so subsequent reads,
            // and the next incremental append, have a fresh checkpoint
            // to build on.
            let records = dao
                .list_live_events(&match_id)
                .await
                .map_err(dao_internal)?;
            if records.is_empty() {
                return Ok(GetMatchScoreResponse::NotFound(Json(ErrorMessage {
                    message: "match has no score".into(),
                })));
            }
            let Some(score) = live_score_from_log(&agg, &records) else {
                return Ok(GetMatchScoreResponse::NotFound(Json(ErrorMessage {
                    message: "match has no score".into(),
                })));
            };
            // `agg.match_.live_seq`, not `max(records.seq)` — see
            // `derive_live_snapshot`'s doc comment for why the latter can
            // undercount once an undo has removed the log's former tip.
            persist_score(dao, &match_id, &score, Some(agg.match_.live_seq)).await;
            score
        }
    };

    hydrate_score_players(dao, &match_id, &mut score).await?;
    Ok(GetMatchScoreResponse::Score(Json(score)))
}

/// One page of a match's live event log, oldest first.
pub(crate) async fn list_live_events(
    dao: &dao::Dao,
    match_id: String,
    cursor: Option<String>,
    limit: Option<u32>,
) -> Result<ListLiveEventsResponse> {
    if dao
        .get_match(&match_id)
        .await
        .map_err(dao_internal)?
        .is_none()
    {
        return Ok(ListLiveEventsResponse::NotFound(Json(ErrorMessage {
            message: "match not found".into(),
        })));
    }

    let page = dao
        .list_live_events_page(&match_id, cursor.as_deref(), page_limit(limit))
        .await
        .map_err(dao_internal)?;
    let items: Vec<LiveEvent> = page.items.iter().map(live_event_from_record).collect();
    Ok(ListLiveEventsResponse::Events(Json(LiveEventPage {
        items,
        next_cursor: page.next_cursor,
    })))
}

pub(super) struct LiveApi;

#[OpenApi]
impl LiveApi {
    /// Get a match's current score.
    ///
    /// The persisted record is saved in the same transaction as every
    /// live-scoring append and undo, so this trusts it directly. It refolds
    /// the log only for a match whose record was never saved (written before
    /// records were transactional, or entered by hand). Manual entry (no live log at
    /// all) always reads the persisted record too — there's nothing else
    /// for it to be caught up with. Not status-gated: this serves the same
    /// `Score` whether the match is still being scored or long finished.
    #[oai(path = "/matches/:match_id/score", method = "get")]
    async fn get_match_score(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<GetMatchScoreResponse> {
        // This handler never needed require_uid's uid resolution (no
        // per-caller permission check — see the doc comment above), so it's
        // the one live-scoring endpoint that checks scope directly rather
        // than through require_uid_scoped.
        require_all(&jwt_data, &[Scope::LiveScoring])?;
        get_match_score(dao, match_id).await
    }

    /// Append live-scoring events.
    ///
    /// Append a batch of live-scoring events (1 to
    /// [`dao::live_score_ops::MAX_LIVE_EVENTS_PER_BATCH`]) to a match's live
    /// event log, atomically. `expected_last_seq` gates ordering and
    /// idempotency: a device with an offline backlog resubmits with whatever
    /// tip it last saw, and a mismatch (another device moved the log on, or
    /// this is a stale retry) comes back as `409 Conflict` rather than
    /// silently reordering or duplicating events.
    #[oai(path = "/matches/:match_id/live/events", method = "post")]
    async fn append_live_events(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<AppendLiveEventsInput>,
    ) -> Result<AppendLiveEventsResponse> {
        // The one endpoint device pairing exists for — scoped so a paired
        // watch can actually call it (see docs/garmin-live-scoring.md).
        let uid = require_uid_scoped(dao, device_touch, &jwt_data, Scope::LiveScoring).await?;
        let input = input.0;
        info!(
            "Appending {} live event(s) to match {match_id} from seq {}",
            input.events.len(),
            input.expected_last_seq
        );

        if input.events.is_empty() {
            return Ok(AppendLiveEventsResponse::ValidationError(Json(
                ErrorMessage {
                    message: "events must not be empty".into(),
                },
            )));
        }
        if input.events.len() > dao::live_score_ops::MAX_LIVE_EVENTS_PER_BATCH {
            return Ok(AppendLiveEventsResponse::ValidationError(Json(
                ErrorMessage {
                    message: format!(
                        "batch of {} exceeds the {}-event limit per request; split larger \
                         offline backlogs into multiple calls",
                        input.events.len(),
                        dao::live_score_ops::MAX_LIVE_EVENTS_PER_BATCH
                    ),
                },
            )));
        }

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(AppendLiveEventsResponse::NotFound(Json(ErrorMessage {
                    message: "match not found".into(),
                })));
            }
        };

        // Only a match admin may record live events — same gate as editing
        // the match (`update_match`). Confirmation now covers the detail
        // these events fold into, so a non-admin writing them isn't just
        // noise, it's data someone else's confirmation would vouch for.
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(AppendLiveEventsResponse::Forbidden(Json(ErrorMessage {
                message: "only a match admin can record live events for this match".into(),
            })));
        }

        let sport = agg.match_.match_type.clone();

        // Every event in the batch must match the match's own sport — a
        // client bug (or stale roster) shouldn't be able to write a football
        // event onto a cricket match's log.
        for (i, e) in input.events.iter().enumerate() {
            let tag = mapping::live_event_sport_tag(&e.event);
            if tag != sport {
                return Ok(AppendLiveEventsResponse::ValidationError(Json(
                    ErrorMessage {
                        message: format!("event {i} has sport `{tag}` but match is `{sport}`"),
                    },
                )));
            }
        }

        let recorded_at = now_iso();
        let new_events: Vec<dao::live_score_ops::NewLiveEvent> = input
            .events
            .iter()
            .map(|e| new_live_event_to_dao(e, &uid, &recorded_at))
            .collect();

        let Some(score) = score_after_append(
            dao,
            &agg,
            &input.events,
            &new_events,
            input.expected_last_seq,
        )
        .await?
        else {
            return Ok(AppendLiveEventsResponse::ValidationError(Json(
                ErrorMessage {
                    message: format!("sport `{sport}` does not support live scoring"),
                },
            )));
        };
        let new_last_seq = input.expected_last_seq + new_events.len() as u32;
        let score_record = match_score_to_record(&score, Some(new_last_seq));

        match dao
            .append_live_events(
                &match_id,
                input.expected_last_seq,
                &new_events,
                &score_record,
            )
            .await
        {
            Ok(_) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(AppendLiveEventsResponse::Conflict(Json(ErrorMessage {
                    message: msg,
                })));
            }
            Err(e) => return Err(dao_internal(e)),
        };

        // Recording a live event is what "starting" a match means, whatever
        // the sport (kickoff for football, the first ball for cricket) — flip
        // a still-scheduled match to `in_progress` here rather than relying
        // on each sport's client to remember a separate status PATCH.
        if agg.match_.status == "scheduled" {
            dao.update_match_meta(
                &match_id,
                None,
                None,
                Some("in_progress"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                &[],
                &[],
            )
            .await
            .map_err(dao_internal)?;
        }

        Ok(AppendLiveEventsResponse::Ok(Json(LiveScoreSnapshot {
            last_seq: new_last_seq,
            score,
        })))
    }

    /// Get the match's live-scoring sequence counter.
    ///
    /// The match's current live-scoring counter — what a client with no
    /// cached mutation response should seed `expected_last_seq` from (a
    /// fresh page load, or a device that's never scored this match before).
    /// Reads `MatchRecord.live_seq` directly off the same `get_match` call
    /// every other match read already makes — no extra table read beyond
    /// that. Deliberately *not* derived from the physical event log's max
    /// seq the way `GET /matches/:match_id/live/events` would suggest:
    /// once any event has ever been undone, `live_seq` permanently outruns
    /// that log's own max (see `Dao::delete_live_event`'s doc comment), so
    /// a client that seeded its append token from the log instead would
    /// send a stale `expected_last_seq` on every append from then on and
    /// get rejected with `Conflict` forever.
    #[oai(path = "/matches/:match_id/live/seq", method = "get")]
    async fn get_live_seq(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<GetLiveSeqResponse> {
        // Scoped: exactly what a paired device seeds expected_last_seq
        // from before its first append (see the doc comment above).
        require_all(&jwt_data, &[Scope::LiveScoring])?;
        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(GetLiveSeqResponse::NotFound(Json(ErrorMessage {
                    message: "match not found".into(),
                })));
            }
        };
        Ok(GetLiveSeqResponse::Ok(Json(LiveSeq {
            last_seq: agg.match_.live_seq,
        })))
    }

    /// List a match's live event log.
    ///
    /// The raw live event log, oldest first — for reconstructing the full
    /// scorecard client-side (see `inningsDeliveriesFromEvents`, used by a
    /// completed match's run-progression graph) or for the scorer's own
    /// delete/amend picker. Paginated: a full multi-innings, unlimited-overs
    /// match can run to thousands of events, which is fine for the
    /// per-item-safe log itself but not something to ship as one response.
    #[oai(path = "/matches/:match_id/live/events", method = "get")]
    async fn list_live_events(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`. Omit for the first page.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListLiveEventsResponse> {
        // Scoped, same as the rest of the live-scoring surface a paired
        // device can reach — the watch app's own undo feature drains
        // this to find the log's real physical tip (see
        // docs/garmin-live-scoring.md), the same reason `agon_ui`'s own
        // undo button already needs it.
        require_all(&jwt_data, &[Scope::LiveScoring])?;
        list_live_events(dao, match_id, cursor, limit).await
    }

    /// Delete the most recent live event.
    ///
    /// Delete a single live event outright — but only the current tip
    /// ("undo the last thing I recorded"). An arbitrary-position delete
    /// would need real conflict resolution to reconcile against a device's
    /// own offline queue (see `live_score`'s module docs); undoing only the
    /// tip doesn't, since there's nothing downstream of it that could have
    /// been built on the thing being removed. History is genuinely removed,
    /// not marked; the returned detail reflects the log as if the event had
    /// never been recorded.
    ///
    /// The tip check itself now lives entirely in `Dao::delete_live_event`
    /// (atomic against the live `live_seq` counter, not a value read a
    /// moment earlier here) — a `Conflict` back from it means `seq` wasn't
    /// the tip at commit time, surfaced the same way as any other "the log
    /// moved on" case.
    #[oai(path = "/matches/:match_id/live/events/:seq", method = "delete")]
    async fn delete_live_event(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(seq): Path<u32>,
    ) -> Result<DeleteLiveEventResponse> {
        // Scoped, same as append_live_events — undo is still live scoring.
        let uid = require_uid_scoped(dao, device_touch, &jwt_data, Scope::LiveScoring).await?;
        info!("Deleting live event {seq} on match {match_id}");

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(DeleteLiveEventResponse::NotFound(Json(ErrorMessage {
                    message: "match not found".into(),
                })));
            }
        };

        // Same gate as recording the event in the first place.
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(DeleteLiveEventResponse::Forbidden(Json(ErrorMessage {
                message: "only a match admin can undo a live event for this match".into(),
            })));
        }

        // The score without this event, saved in the same transaction as the
        // delete. The counter after the delete is one past the one read now.
        let sport = &agg.match_.match_type;
        let Some(score) = score_after_undo(dao, &agg, seq).await? else {
            return Ok(DeleteLiveEventResponse::ValidationError(Json(
                ErrorMessage {
                    message: format!("sport `{sport}` does not support live scoring"),
                },
            )));
        };
        let score_record = match_score_to_record(&score, Some(agg.match_.live_seq + 1));

        let deleted = match dao
            .delete_live_event(&match_id, seq, agg.match_.live_seq, &score_record)
            .await
        {
            Ok(deleted) => deleted,
            Err(dao::DaoError::NotFound(_)) => {
                return Ok(DeleteLiveEventResponse::NotFound(Json(ErrorMessage {
                    message: "live event not found".into(),
                })));
            }
            Err(dao::DaoError::Conflict(_)) => {
                return Ok(DeleteLiveEventResponse::ValidationError(Json(
                    ErrorMessage {
                        message: "only the most recently recorded event can be undone".into(),
                    },
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        };

        // Undoing a match's only recorded event leaves its live log empty —
        // the same state it was in before the first event ever auto-promoted
        // it to `in_progress` (see `append_live_events`), so reverse that
        // promotion rather than leaving the match stuck "live" with nothing
        // in its log. Skipped once a score has actually been confirmed
        // (finishing a live-scored match, or a later manual score edit),
        // since that's a real result to preserve, not a promotion to undo.
        if deleted.log_now_empty
            && agg.match_.status == "in_progress"
            && agg.match_.confirmed_score.is_none()
        {
            dao.update_match_meta(
                &match_id,
                None,
                None,
                Some("scheduled"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                &[],
                &[],
            )
            .await
            .map_err(dao_internal)?;
        }

        Ok(DeleteLiveEventResponse::Ok(Json(LiveScoreSnapshot {
            last_seq: deleted.new_tip,
            score,
        })))
    }

    /// Amend a live event (unsupported).
    ///
    /// Amending an event in place isn't supported: it would need real
    /// conflict resolution to reconcile against a device's own offline
    /// queue, the way appends and tip-only deletes don't. The correction
    /// path for "recorded the wrong facts" is delete-and-reappend, currently
    /// restricted to the tip — see `delete_live_event`.
    #[oai(path = "/matches/:match_id/live/events/:seq", method = "patch")]
    async fn amend_live_event(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(seq): Path<u32>,
        input: Json<LiveEventInput>,
    ) -> Result<AmendLiveEventResponse> {
        require_uid(dao, &jwt_data).await?;
        let _ = (match_id, seq, input);
        Ok(AmendLiveEventResponse::ValidationError(PlainText(
            "amending a live event in place isn't supported; delete and re-append instead \
             (only the most recently recorded event can be deleted)"
                .into(),
        )))
    }
}
