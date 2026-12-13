//! Submission construction is shared. Creation needs a participant, while
//! a full match admin can settle an edit immediately, even when playing.
use super::roster::Roster;
use crate::mapping::{
    dao_internal, is_live_scored_sport, match_score_from_record, resolve_score_ids, score_side_ids,
    score_to_record,
};
use crate::match_rules::submitted_winner;
use crate::models::{CreateMatchInput, Score, UpdateMatchInput};
use crate::util::{new_id, now_iso};
use agon_services_core::dao::{
    self,
    match_ops::MatchAggregate,
    records::{ConfirmedScoreRecord, MatchPlayerRecord, PendingScoreRecord, ScoreSubmissionRecord},
};

pub(super) struct Submission {
    pub pending: PendingScoreRecord,
    pub history: ScoreSubmissionRecord,
}

fn resolve_result(
    score: &Score,
    sides: &[String],
    reported: Option<String>,
) -> ConfirmedScoreRecord {
    ConfirmedScoreRecord {
        score: score_to_record(score),
        winner_side_id: submitted_winner(score, sides, reported),
    }
}

/// The match summary and the audit entry must identify the same
/// submission, score, winner and initial confirmation.
fn submit(
    result: ConfirmedScoreRecord,
    player_id: String,
    side_id: String,
    now: String,
) -> Submission {
    let ConfirmedScoreRecord {
        score: score_rec,
        winner_side_id: resolved_winner,
    } = result;
    let submission_id = new_id();
    let confirmation = dao::records::ScoreConfirmationRecord {
        side_id: side_id.clone(),
        confirmed_by_player_id: player_id.clone(),
        confirmed_at: now.clone(),
    };
    let pending = dao::records::PendingScoreRecord {
        submission_id: submission_id.clone(),
        score: score_rec.clone(),
        winner_side_id: resolved_winner.clone(),
        confirmations: vec![confirmation],
    };
    let submission = dao::records::ScoreSubmissionRecord {
        submission_id,
        score: score_rec,
        winner_side_id: resolved_winner,
        status: String::from("pending"),
        submitted_by_player_id: player_id.clone(),
        submitted_at: now.clone(),
        // Seed the submitter's side as confirmed, so once the other
        // side responds "confirm" the submission is fully confirmed.
        responses: vec![dao::records::ScoreResponseRecord {
            side_id,
            responded_by_player_id: player_id,
            response: String::from("confirm"),
            responded_at: now,
        }],
    };

    Submission {
        pending,
        history: submission,
    }
}

pub(super) fn initial(
    input: &CreateMatchInput,
    roster: &Roster,
    now: &str,
) -> Result<Option<Submission>, String> {
    let Some(score) = &input.score else {
        return Ok(None);
    };
    let resolved = resolve_score_ids(score, &roster.side_ids, &roster.player_ids)
        .ok_or("score references an unknown side or player")?;
    let reported = input
        .winner_side_id
        .as_ref()
        .and_then(|id| roster.side_ids.get(id))
        .cloned();
    let side_ids: Vec<_> = roster.side_ids.values().cloned().collect();
    let outcome = resolve_result(&resolved, &side_ids, reported);
    let (player, side) = roster.creator.as_ref().ok_or(
        "a score can only be submitted by a participant; set creator_side_client_id to record the result",
    )?;
    Ok(Some(submit(
        outcome,
        player.clone(),
        side.clone(),
        now.to_owned(),
    )))
}

pub(super) async fn live_score(
    dao: &dao::Dao,
    agg: &MatchAggregate,
) -> poem::Result<Option<Score>> {
    let sport = &agg.match_.match_type;
    if !is_live_scored_sport(sport) {
        return Ok(None);
    }
    let record = dao
        .get_match_score(&agg.match_.id, sport)
        .await
        .map_err(dao_internal)?;
    Ok(record.as_ref().map(match_score_from_record))
}

/// Check manual submissions even during live play, before replacing any detail.
pub(super) async fn conflicts_with_live(
    dao: &dao::Dao,
    agg: &MatchAggregate,
    input: &UpdateMatchInput,
) -> poem::Result<bool> {
    let Some(score) = &input.score else {
        return Ok(false);
    };
    let Some(live) = live_score(dao, agg).await? else {
        return Ok(false);
    };
    Ok(score_to_record(score) != score_to_record(&live)
        && !input.override_live_score.unwrap_or(false))
}

/// Existing matches use stored side IDs, including when closing a round.
pub(super) fn match_result(
    agg: &MatchAggregate,
    score: &Score,
    reported: Option<String>,
) -> Result<ConfirmedScoreRecord, String> {
    if score_side_ids(score)
        .into_iter()
        .any(|id| !agg.match_.sides.contains_key(id))
    {
        return Err("score references a side that is not part of this match".into());
    }
    let side_ids: Vec<_> = agg.sides.iter().map(|s| s.side_id.clone()).collect();
    Ok(resolve_result(score, &side_ids, reported))
}

pub(super) enum Editor<'a> {
    MatchAdmin,
    SideAdmin(&'a str),
}

impl Editor<'_> {
    fn submitter(&self, players: &[MatchPlayerRecord], uid: &str) -> Option<(String, String)> {
        let Self::SideAdmin(granted_side) = self else {
            return None;
        };
        // A non-playing side admin uses the grant and their account ID.
        let player = players.iter().find(|p| p.user_id.as_deref() == Some(uid));
        Some(match player {
            Some(MatchPlayerRecord {
                player_id,
                side_id: Some(side),
                ..
            }) => (player_id.clone(), side.clone()),
            _ => (uid.to_owned(), (*granted_side).to_owned()),
        })
    }
}

pub(super) enum Change {
    Unchanged,
    Confirm(ConfirmedScoreRecord),
    Pending(Submission),
}

pub(super) fn edit(
    agg: &MatchAggregate,
    input: &UpdateMatchInput,
    resulting_status: &str,
    editor: Editor<'_>,
    uid: &str,
) -> Result<Change, String> {
    let Some(score) = &input.score else {
        if resulting_status == "completed"
            && agg.match_.confirmed_score.is_none()
            && agg.match_.pending_score.is_none()
        {
            return Err("a completed match needs a score".into());
        }
        return Ok(Change::Unchanged);
    };
    let outcome = match_result(agg, score, input.winner_side_id.clone())?;
    if agg
        .match_
        .confirmed_score
        .as_ref()
        .is_some_and(|cs| cs.score == outcome.score && cs.winner_side_id == outcome.winner_side_id)
    {
        return Ok(Change::Unchanged);
    }
    match editor.submitter(&agg.players, uid) {
        Some((player, side)) => Ok(Change::Pending(submit(outcome, player, side, now_iso()))),
        None => Ok(Change::Confirm(outcome)),
    }
}
