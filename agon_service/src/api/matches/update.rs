use super::{
    ranked, roster,
    scoring::{self, Change, Editor},
    validation::{self, JoinSettings},
    write,
};
use crate::access::{DeviceTouchCache, check_scope, require_uid_scoped};
use crate::assets::Assets;
use crate::auth::{JwtClaims, SCOPE_LIVE_SCORING};
use crate::mapping::{
    dao_internal, location_to_record, match_format_to_record, match_score_to_record,
    match_status_str,
};
use crate::match_rules::update_match_input_is_scoring_only;
use crate::models::{Match, UpdateMatchInput};
use crate::permissions::{caller_is_match_admin, caller_side_admin_side_id};
use agon_services_core::dao::{self, match_ops::MatchAggregate, records::HeaderPhotoRecord};
use poem::http::StatusCode;
use poem::{Error, Result};
use poem_openapi::ApiResponse;
use poem_openapi::payload::{Json, PlainText};
use tracing::info;

#[derive(ApiResponse)]
pub(super) enum UpdateMatchResponse {
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller is not a participant in this match, so may not edit it.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The submitted `score` doesn't match what the server derives from the
    /// match's own persisted live detail. Refresh and resubmit, or set
    /// `override_live_score` to submit it anyway.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

pub(super) async fn update_match(
    dao: &dao::Dao,
    assets: &Assets,
    device_touch: &DeviceTouchCache,
    jwt_data: JwtClaims,
    match_id: String,
    mut input: UpdateMatchInput,
) -> Result<UpdateMatchResponse> {
    info!("Updating match {match_id}");
    // A paired watch may only finish a match (`status: completed`, scoring
    // fields at most); it can't edit anything else about it.
    check_scope(&jwt_data, Some(SCOPE_LIVE_SCORING))?;
    let device_caller = jwt_data.device_scope.is_some();
    if device_caller
        && !(update_match_input_is_scoring_only(&input)
            && matches!(input.status, Some(crate::models::MatchStatus::Completed)))
    {
        return Ok(UpdateMatchResponse::Forbidden(PlainText(
            "a paired device can only finish a match".into(),
        )));
    }
    let uid = require_uid_scoped(dao, device_touch, &jwt_data, SCOPE_LIVE_SCORING).await?;

    // Load the current state (404 if missing).
    let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
        return Ok(UpdateMatchResponse::NotFound(PlainText(
            "match not found".into(),
        )));
    };

    let Some(editor) = authorize(dao, &agg, &uid, &input).await? else {
        return Ok(UpdateMatchResponse::Forbidden(PlainText(
            "only a match admin can edit this match".into(),
        )));
    };
    let changes = match validate_edit(&agg, &input) {
        Ok(changes) => changes,
        Err(msg) => return Ok(UpdateMatchResponse::ValidationError(PlainText(msg))),
    };

    if let Some(msg) = roster::invalid_guest(dao, &agg, &input).await? {
        return Ok(UpdateMatchResponse::ValidationError(PlainText(msg)));
    }

    // None leaves the header alone. An explicit empty list clears it.
    let photos = match &input.header_photo_asset_ids {
        Some(ids) => match write::header_photos(dao, &uid, ids).await? {
            Ok(photos) => Some(photos),
            Err(msg) => return Ok(UpdateMatchResponse::ValidationError(PlainText(msg))),
        },
        None => None,
    };
    let resulting_status = changes.status.unwrap_or(&agg.match_.status);
    if resulting_status == "cancelled" && input.score.is_some() {
        return Ok(UpdateMatchResponse::ValidationError(PlainText(
            "a cancelled match cannot be scored".into(),
        )));
    }

    if let Err(msg) = validation::edited_sides(&agg, &input, &changes.settings) {
        return Ok(UpdateMatchResponse::ValidationError(PlainText(msg)));
    }
    if scoring::conflicts_with_live(dao, &agg, &input).await? {
        return Ok(UpdateMatchResponse::Conflict(PlainText(
            "the submitted score doesn't match the match's live result — refresh \
                 and resubmit, or set override_live_score to submit it anyway"
                .into(),
        )));
    }
    // Only a paired device may finish an edit using the live result alone.
    if device_caller && input.score.is_none() {
        input.score = scoring::live_score(dao, &agg).await?;
    }
    let score = match scoring::edit(&agg, &input, resulting_status, editor, &uid) {
        Ok(score) => score,
        Err(msg) => return Ok(UpdateMatchResponse::ValidationError(PlainText(msg))),
    };
    persist_edit(dao, &agg, &input, changes, photos, score).await?;
    // Return the updated aggregate.
    let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
        return Ok(UpdateMatchResponse::NotFound(PlainText(
            "match not found".into(),
        )));
    };
    let i_liked = dao
        .has_liked_match(&match_id, &uid)
        .await
        .map_err(dao_internal)?;

    let m = write::response(dao, assets, &uid, &agg, i_liked).await?;
    Ok(UpdateMatchResponse::Match(Json(m)))
}

async fn authorize<'a>(
    dao: &dao::Dao,
    agg: &'a MatchAggregate,
    uid: &str,
    input: &UpdateMatchInput,
) -> Result<Option<Editor<'a>>> {
    if caller_is_match_admin(dao, agg, uid).await? {
        return Ok(Some(Editor::MatchAdmin));
    }
    if update_match_input_is_scoring_only(input) {
        return Ok(caller_side_admin_side_id(&agg.match_, uid).map(Editor::SideAdmin));
    }
    Ok(None)
}

/// Only changed fields belong in the DAO update. Re-sending the current
/// ranked flag must not trigger a ranked transition.
struct Edit {
    settings: Vec<JoinSettings>,
    status: Option<&'static str>,
    starts_at: Option<String>,
    ranked: Option<bool>,
}

fn validate_edit(agg: &MatchAggregate, input: &UpdateMatchInput) -> Result<Edit, String> {
    let settings = validation::join_settings(agg, input)?;
    if input.format.is_some() && agg.match_.status != "scheduled" {
        return Err("match format cannot be changed once scoring has started".into());
    }
    validation::check_format(&agg.match_.match_type, input.format.as_ref())?;
    let status = input.status.as_ref().map(match_status_str);
    let starts_at = input
        .starts_at
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    let ranked = ranked::edit(
        agg,
        input,
        status.unwrap_or(&agg.match_.status),
        starts_at.as_deref(),
        chrono::Utc::now(),
    )?;
    Ok(Edit {
        settings,
        status,
        starts_at,
        ranked,
    })
}

fn write_error(e: dao::DaoError) -> Error {
    match e {
        dao::DaoError::NotFound(_) => Error::from_string("match not found", StatusCode::NOT_FOUND),
        other => dao_internal(other),
    }
}

async fn persist_edit(
    dao: &dao::Dao,
    agg: &MatchAggregate,
    input: &UpdateMatchInput,
    changes: Edit,
    header_photos: Option<Vec<HeaderPhotoRecord>>,
    score: Change,
) -> Result<()> {
    let match_id = &agg.match_.id;
    let mut status = changes.status;
    if !matches!(score, Change::Unchanged) && status.is_none() && agg.match_.status != "completed" {
        status = Some("completed");
    }
    // The nested option encodes leave alone, clear, or replace. A direct
    // confirmation supersedes any outstanding request for approval.
    let (confirmed, pending) = match score {
        Change::Unchanged => (None, None),
        Change::Confirm(result) => (Some(result), Some(None)),
        Change::Pending(pair) => {
            dao.put_score_submission(match_id, &pair.history)
                .await
                .map_err(dao_internal)?;
            (None, Some(Some(pair.pending)))
        }
    };
    if let Some(ds) = &input.detailed_score {
        let record = match_score_to_record(ds, None);
        dao.put_match_score(match_id, &record)
            .await
            .map_err(dao_internal)?;
    }

    // Side renames, validated above — folded into the same `UpdateItem`
    // call as the rest of the metadata below so the two are atomic
    // together (both land, or neither does).
    let side_name_updates: Vec<(String, Option<String>)> = input
        .side_names
        .iter()
        .flatten()
        .map(|r| (r.side_id.clone(), r.name.clone()))
        .collect();

    let side_colour_updates: Vec<(String, Option<String>)> = input
        .side_colours
        .iter()
        .flatten()
        .map(|r| (r.side_id.clone(), r.colour.clone()))
        .collect();

    // Apply metadata + resolved score + side renames/recolours in one update.
    dao.update_match_meta(
        match_id,
        input.name.as_deref(),
        input.description.as_deref(),
        status,
        changes.starts_at.as_deref(),
        confirmed,
        pending,
        header_photos,
        input.format.as_ref().map(match_format_to_record),
        input.location.as_ref().map(location_to_record),
        changes.ranked,
        &side_name_updates,
        &side_colour_updates,
    )
    .await
    .map_err(write_error)?;
    if input.allow_unassigned.is_some() || !changes.settings.is_empty() {
        dao.update_match_join_settings(match_id, input.allow_unassigned, &changes.settings)
            .await
            .map_err(write_error)?;
    }
    roster::apply_edits(dao, agg, input).await
}
