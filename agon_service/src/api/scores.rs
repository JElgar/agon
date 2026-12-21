use crate::access::{AuthSchema, require_uid};
use crate::mapping::{dao_internal, score_submission_from_record};
use crate::models::{RespondToScoreInput, ScoreResponseKind, ScoreSubmission};
use crate::pagination::MAX_PAGE_LIMIT;
use crate::util::now_iso;
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

#[derive(ApiResponse)]
enum SubmitScoreResponse {
    #[oai(status = 200)]
    Submission(Json<ScoreSubmission>),

    /// The score is invalid (e.g. references a player without a side, or the
    /// match is Scheduled/Cancelled and cannot be scored).
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum RespondToScoreResponse {
    #[oai(status = 200)]
    Submission(Json<ScoreSubmission>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is not a participant of the side they are responding for, or
    /// the submission has already been superseded.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListScoreSubmissionsResponse {
    #[oai(status = 200)]
    Submissions(Json<Vec<ScoreSubmission>>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

pub(super) struct ScoresApi;

#[OpenApi]
impl ScoresApi {
    #[oai(
        path = "/matches/:match_id/score-submissions",
        method = "get",
        operation_id = "list_score_submissions"
    )]
    async fn list_score_submissions(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ListScoreSubmissionsResponse> {
        info!("Listing score submissions for match {match_id}");

        // 404 if the match itself is missing.
        if dao
            .get_match(&match_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListScoreSubmissionsResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        }

        // Full history (newest first). The endpoint is not paginated, so drain
        // the pages.
        let mut items = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = dao
                .list_score_submissions(&match_id, cursor.as_deref(), MAX_PAGE_LIMIT)
                .await
                .map_err(dao_internal)?;
            items.extend(page.items.iter().map(score_submission_from_record));
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }
        // Stored oldest-first; present newest-first.
        items.reverse();
        Ok(ListScoreSubmissionsResponse::Submissions(Json(items)))
    }

    #[oai(
        path = "/matches/:match_id/score-submissions/:submission_id/respond",
        method = "post",
        operation_id = "respond_to_score_submission"
    )]
    async fn respond_to_score_submission(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(submission_id): Path<String>,
        input: Json<RespondToScoreInput>,
    ) -> Result<RespondToScoreResponse> {
        info!(
            "Responding to score submission {submission_id} on match {match_id}: {:?}",
            input.response
        );

        let uid = require_uid(dao, &jwt_data).await?;
        // The match tells us the sides and which side the caller plays for.
        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(RespondToScoreResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        // Caller's player row (by linked user id), and the side they're on.
        let caller_player = agg
            .players
            .iter()
            .find(|p| p.user_id.as_deref() == Some(uid.as_str()));
        let (caller_player_id, caller_side_id) = match caller_player.and_then(|p| {
            p.side_id
                .as_ref()
                .map(|sid| (p.player_id.clone(), sid.clone()))
        }) {
            Some(pair) => pair,
            None => {
                return Ok(RespondToScoreResponse::Forbidden(PlainText(
                    "only an assigned participant may respond to the score".into(),
                )));
            }
        };

        let mut submission = match dao
            .get_score_submission(&match_id, &submission_id)
            .await
            .map_err(dao_internal)?
        {
            Some(s) => s,
            None => {
                return Ok(RespondToScoreResponse::NotFound(PlainText(
                    "score submission not found".into(),
                )));
            }
        };
        // Can only respond to a pending submission.
        if submission.status != "pending" {
            return Ok(RespondToScoreResponse::Forbidden(PlainText(
                "this submission is no longer pending".into(),
            )));
        }

        let previous = submission.responses.clone();
        let now = now_iso();
        match input.0.response {
            ScoreResponseKind::Dispute => {
                submission
                    .responses
                    .push(dao::records::ScoreResponseRecord {
                        side_id: caller_side_id,
                        responded_by_player_id: caller_player_id,
                        response: String::from("dispute"),
                        responded_at: now.clone(),
                    });
                submission.status = String::from("disputed");
            }
            ScoreResponseKind::Confirm => {
                // Record this side's confirmation (idempotent per side).
                if !submission
                    .responses
                    .iter()
                    .any(|r| r.side_id == caller_side_id)
                {
                    submission
                        .responses
                        .push(dao::records::ScoreResponseRecord {
                            side_id: caller_side_id.clone(),
                            responded_by_player_id: caller_player_id,
                            response: String::from("confirm"),
                            responded_at: now.clone(),
                        });
                }
                // Every side except the submitter's must confirm. The submitter's
                // side counts as implicitly confirmed (they proposed it).
                let confirmed_sides: std::collections::HashSet<&str> = submission
                    .responses
                    .iter()
                    .filter(|r| r.response == "confirm")
                    .map(|r| r.side_id.as_str())
                    .collect();
                let all_confirmed = agg
                    .sides
                    .iter()
                    .all(|side| confirmed_sides.contains(side.side_id.as_str()));

                if all_confirmed {
                    submission.status = String::from("confirmed");
                }
            }
        }

        match dao
            .respond_to_score(&match_id, &submission, &previous)
            .await
        {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(_)) => {
                return Ok(RespondToScoreResponse::Forbidden(PlainText(
                    "the active score or responses changed, refresh before responding".into(),
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        Ok(RespondToScoreResponse::Submission(Json(
            score_submission_from_record(&submission),
        )))
    }
}
