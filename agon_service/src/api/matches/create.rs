use super::{ranked, roster, scoring, tournament, validation, write};
use crate::access::require_uid;
use crate::assets::Assets;
use crate::auth::JwtClaims;
use crate::mapping::{dao_internal, location_to_record, match_format_to_record, match_type_tag};
use crate::match_rules::MAX_SCHEDULED_START_IN_PAST;
use crate::models::{CreateMatchInput, Match};
use crate::util::{new_id, now_iso};
use agon_services_core::dao::{
    self,
    match_ops::MatchAggregate,
    records::{HeaderPhotoRecord, InvitationRecord, ScoreSubmissionRecord},
};
use poem::Result;
use poem_openapi::ApiResponse;
use poem_openapi::payload::{Json, PlainText};
use std::collections::HashMap;
use tracing::info;

#[cfg(test)]
mod tests;

#[derive(ApiResponse)]
pub(super) enum CreateMatchResponse {
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

pub(super) async fn create_match(
    dao: &dao::Dao,
    assets: &Assets,
    jwt_data: JwtClaims,
    mut input: CreateMatchInput,
) -> Result<CreateMatchResponse> {
    info!("Creating match {}", input.name);
    let uid = require_uid(dao, &jwt_data).await?;

    let tournament = match tournament::resolve_sides(dao, &uid, &mut input).await? {
        Ok(resolved) => resolved,
        Err(msg) => return Ok(CreateMatchResponse::ValidationError(PlainText(msg))),
    };
    let ids = input.header_photo_asset_ids.as_deref().unwrap_or_default();
    let photos = match write::header_photos(dao, &uid, ids).await? {
        Ok(photos) => photos,
        Err(msg) => return Ok(CreateMatchResponse::ValidationError(PlainText(msg))),
    };
    let mut plan = match prepare_match(input, &uid, &tournament.squads, photos) {
        Ok(plan) => plan,
        Err(msg) => return Ok(CreateMatchResponse::ValidationError(PlainText(msg))),
    };
    let agg = &mut plan.aggregate;
    let result = match tournament.rotating {
        Some(tournament) => {
            dao.create_rotating_round(tournament, &mut agg.match_, &agg.players, None)
                .await
        }
        None => dao.create_match(&agg.match_, &agg.players).await,
    };
    match result {
        Ok(()) => {}
        Err(dao::DaoError::Conflict(msg)) => {
            return Ok(CreateMatchResponse::ValidationError(PlainText(msg)));
        }
        Err(e) => return Err(dao_internal(e)),
    }
    // Only conflicts from the creation transaction are input errors.
    // Subsequent writes retain their original service-error responses.
    for invitation in &plan.invitations {
        dao.create_invitation(invitation)
            .await
            .map_err(dao_internal)?;
    }
    if let Some(submission) = &plan.submission {
        dao.put_score_submission(&agg.match_.id, submission)
            .await
            .map_err(dao_internal)?;
    }

    let m = write::response(dao, assets, &uid, agg, false).await?;
    Ok(CreateMatchResponse::Match(Json(m)))
}

fn validate_start(
    starts_at: chrono::DateTime<chrono::Utc>,
    has_score: bool,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), String> {
    if has_score {
        if starts_at > now {
            return Err("a completed match's time must be in the past".to_string());
        }
    } else if starts_at <= now - MAX_SCHEDULED_START_IN_PAST {
        return Err(format!(
            "a scheduled match's time can't be more than {} hours in the past",
            MAX_SCHEDULED_START_IN_PAST.num_hours()
        ));
    }

    Ok(())
}

struct NewMatch {
    aggregate: MatchAggregate,
    invitations: Vec<InvitationRecord>,
    submission: Option<ScoreSubmissionRecord>,
}

fn prepare_match(
    input: CreateMatchInput,
    uid: &str,
    squads: &tournament::Squads,
    header_photos: Vec<HeaderPhotoRecord>,
) -> Result<NewMatch, String> {
    validation::new_sides(&input.sides, &squads.by_side)?;
    validation::check_format(match_type_tag(&input.match_type), input.format.as_ref())?;
    ranked::creation(&input)?;
    validate_start(input.starts_at, input.score.is_some(), chrono::Utc::now())?;

    let now = now_iso();
    let match_id = new_id();
    let roster = roster::build(&input, uid, &match_id, &now, squads)?;
    let initial = scoring::initial(&input, &roster, &now)?;
    let status = if initial.is_some() {
        "completed"
    } else {
        "scheduled"
    };
    let (pending_score, submission) = match initial {
        Some(pair) => (Some(pair.pending), Some(pair.history)),
        None => (None, None),
    };
    let match_record = dao::records::MatchRecord {
        id: match_id,
        created_by_user_id: uid.to_owned(),
        name: input.name,
        description: input.description,
        match_type: match_type_tag(&input.match_type).to_string(),
        status: status.to_string(),
        starts_at: input
            .starts_at
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        allow_unassigned: input.allow_unassigned.unwrap_or(true),
        // The creation transaction recomputes counts and previews from the roster.
        total_player_count: 0,
        location: input.location.as_ref().map(location_to_record),
        series_id: None,
        tournament_id: input.tournament_id,
        // Rotating rounds are numbered by the creation transaction.
        tournament_round: None,
        header_photos,
        sides: roster.sides,
        confirmed_score: None,
        pending_score,
        like_count: 0,
        comment_count: 0,
        live_seq: 0,
        live_tip_seq: None,
        format: input.format.as_ref().map(match_format_to_record),
        // Friendly unless the organiser asked for ranked. Unconstrained on
        // purpose, even for an already-played match (a score and a past
        // `starts_at`) whose creator picks this knowing the result: there
        // is no earlier moment to have picked it at, and refusing to rate
        // after-the-fact results would refuse most amateur sport.
        // `CreateMatchInput::ranked` has the full argument, including the
        // gap confirmation doesn't close.
        ranked: input.ranked.unwrap_or(false),
        // The organiser owns the match even when they have no roster entry.
        authority: HashMap::from([(uid.to_owned(), dao::records::MatchPlayerRole::Owner)]),
        // No side-admin grants at creation — an organiser adds them
        // afterwards, via `PUT /matches/:match_id/sides/:side_id/admins`.
        side_authority: HashMap::new(),
        // Not configurable at creation — an organiser opens a match to
        // the public afterwards, via the open-join settings endpoint.
        open_join: None,
        open_joined_count: 0,
        created_at: now,
    };

    Ok(NewMatch {
        aggregate: MatchAggregate::from_records(match_record, roster.players),
        invitations: roster.invitations,
        submission,
    })
}
