use crate::access::{AuthSchema, require_uid};
use crate::joining::{
    caller_meets_eligibility_rules, open_full_reason, open_join_effective_policy,
    open_join_individual_scope, open_join_max_open_spots, resolve_join_target,
};
use crate::mapping;
use crate::mapping::dao_internal;
use crate::membership::{JoinRequest, JoinRequestInput};
use crate::models::{ApiError, ApiErrorKind};
use crate::permissions::{caller_is_match_admin, caller_is_participant};
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};

/// Request to join a match through its open-join policy — `POST
/// /matches/:match_id/join-requests`. Used only when the policy requires
/// approval; otherwise `POST /matches/:match_id/join` seats the caller
/// directly. See `JoinRequestInput`'s doc comment.
#[derive(ApiResponse)]
enum CreateJoinRequestResponse {
    #[oai(status = 201)]
    Request(Json<JoinRequest>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is already on the roster, or already has a request
    /// (pending or decided) for this match.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

/// List a match's join requests, oldest-requested first — admin-only, same
/// as `GET /matches/:match_id/waitlist`.
#[derive(ApiResponse)]
enum ListJoinRequestsResponse {
    #[oai(status = 200)]
    Requests(Json<Vec<JoinRequest>>),

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Approve or decline a pending join request — admin-only.
#[derive(ApiResponse)]
enum DecideJoinRequestResponse {
    /// Approved: the requester is now seated and the match/side headcounts
    /// already reflect it. Declined: the request is marked `Declined`;
    /// nothing else changes.
    #[oai(status = 204)]
    Ok,

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(Json<ApiError>),

    /// The match doesn't exist, or there's no such request.
    #[oai(status = 404)]
    NotFound(Json<ApiError>),

    /// The request is no longer pending (already decided), or (approving
    /// only) a cap has been reached since the caller's own read.
    #[oai(status = 409)]
    Conflict(Json<ApiError>),
}

pub(super) struct JoinRequestsApi;

#[OpenApi]
impl JoinRequestsApi {
    /// Request to join a match through its open-join policy.
    ///
    /// Only for a match whose policy has `requires_approval: true` —
    /// otherwise `POST /matches/:match_id/join` seats the caller directly,
    /// same eligibility rules either way. An admin later approves or
    /// declines via `POST .../join-requests/:user_id/approve|decline`.
    #[oai(
        path = "/matches/:match_id/join-requests",
        method = "post",
        operation_id = "create_join_request"
    )]
    async fn create_join_request(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<JoinRequestInput>,
    ) -> Result<CreateJoinRequestResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(CreateJoinRequestResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if caller_is_participant(&agg.players, &uid) {
            return Ok(CreateJoinRequestResponse::Conflict(PlainText(
                "you're already on this match's roster".into(),
            )));
        }
        let Some(scope) = open_join_individual_scope(&agg) else {
            return Ok(CreateJoinRequestResponse::ValidationError(PlainText(
                "this match isn't open for individuals to join".into(),
            )));
        };
        let side_id = match resolve_join_target(&scope, input.side_id.as_deref(), &agg.sides) {
            Ok(t) => t,
            Err(msg) => return Ok(CreateJoinRequestResponse::ValidationError(PlainText(msg))),
        };
        // Checked against the *resolved* target, not up front — under
        // `PerSide` each candidate side can carry different rules/approval.
        let policy = open_join_effective_policy(&agg, side_id.as_deref())
            .expect("a resolved open-join target always has an effective policy");
        if !policy.requires_approval {
            return Ok(CreateJoinRequestResponse::ValidationError(PlainText(
                "this match doesn't need a request — join it directly instead".into(),
            )));
        }
        if let Some(reason) = caller_meets_eligibility_rules(dao, policy.rules, &agg, &uid).await? {
            return Ok(CreateJoinRequestResponse::ValidationError(PlainText(
                reason,
            )));
        }

        let request = dao::records::MatchJoinRequestRecord {
            user_id: uid.clone(),
            side_id,
            requested_at: now_iso(),
            status: "pending".into(),
            decided_at: None,
            decided_by_user_id: None,
        };
        if let Err(e) = dao.create_join_request_tx(&match_id, &request).await {
            return match e {
                dao::DaoError::Conflict(msg) => {
                    Ok(CreateJoinRequestResponse::Conflict(PlainText(msg)))
                }
                other => Err(dao_internal(other)),
            };
        }

        let users = dao
            .batch_get_users(std::slice::from_ref(&uid))
            .await
            .map_err(dao_internal)?;
        Ok(CreateJoinRequestResponse::Request(Json(
            mapping::join_request_response(&request, &users),
        )))
    }

    /// List a match's join requests, oldest-requested first.
    ///
    /// Match-admin only.
    #[oai(
        path = "/matches/:match_id/join-requests",
        method = "get",
        operation_id = "list_join_requests"
    )]
    async fn list_join_requests(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ListJoinRequestsResponse> {
        let uid = require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(ListJoinRequestsResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(ListJoinRequestsResponse::Forbidden(PlainText(
                "only a match admin can see this match's join requests".into(),
            )));
        }

        let requests = dao
            .list_join_requests(&match_id)
            .await
            .map_err(dao_internal)?;
        let user_ids: Vec<String> = requests.iter().map(|r| r.user_id.clone()).collect();
        let users = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;
        let out = requests
            .iter()
            .map(|r| mapping::join_request_response(r, &users))
            .collect();
        Ok(ListJoinRequestsResponse::Requests(Json(out)))
    }

    /// Approve a pending join request.
    ///
    /// Match-admin only. Seats the requester atomically with marking the
    /// request `Approved` — see `Dao::approve_join_request_tx`'s doc
    /// comment. `Conflict` if a cap has been reached since the caller's own
    /// read, or the request is no longer pending.
    #[oai(
        path = "/matches/:match_id/join-requests/:user_id/approve",
        method = "post",
        operation_id = "approve_join_request"
    )]
    async fn approve_join_request(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
    ) -> Result<DecideJoinRequestResponse> {
        let uid = require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(DecideJoinRequestResponse::NotFound(Json(ApiError::new(
                    ApiErrorKind::NotFound,
                    "match not found",
                ))));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(DecideJoinRequestResponse::Forbidden(Json(ApiError::new(
                ApiErrorKind::Forbidden,
                "only a match admin can decide a join request",
            ))));
        }
        let Some(request) = dao
            .get_join_request(&match_id, &user_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(DecideJoinRequestResponse::NotFound(Json(ApiError::new(
                ApiErrorKind::NotFound,
                "no such join request",
            ))));
        };
        if request.status != "pending" {
            return Ok(DecideJoinRequestResponse::Conflict(Json(ApiError::new(
                ApiErrorKind::AlreadyOnRoster,
                "this request is no longer pending",
            ))));
        }

        let max_open_spots = agg
            .match_
            .open_join
            .as_ref()
            .and_then(open_join_max_open_spots);
        if let Some((kind, message)) =
            open_full_reason(&agg, request.side_id.as_deref(), max_open_spots)
        {
            return Ok(DecideJoinRequestResponse::Conflict(Json(ApiError::new(
                kind, message,
            ))));
        }
        // Nothing is gated on rating consent any more (see
        // `move_in_from_waitlist`'s own comment on this), and a join
        // request always names a real account
        // (`MatchJoinRequestRecord`'s doc comment), so the one rule that
        // survives elsewhere — no guests in a ranked match — cannot fire
        // here either.

        let target_side = request
            .side_id
            .as_ref()
            .and_then(|sid| agg.sides.iter().find(|s| &s.side_id == sid));
        let player = dao::records::MatchPlayerRecord {
            player_id: new_id(),
            user_id: Some(request.user_id.clone()),
            display_name: None,
            side_id: request.side_id.clone(),
            is_member_of_team: None,
            invitation: None,
            joined_via: Some(dao::records::JoinSourceRecord::Open),
        };
        let now = now_iso();
        if let Err(e) = dao
            .approve_join_request_tx(
                &match_id,
                &user_id,
                &uid,
                &now,
                &player,
                target_side.and_then(|s| s.max_players),
                agg.effective_max_players(),
                target_side.and_then(|s| s.max_open_spots),
                max_open_spots,
                &agg.match_.starts_at,
                &now,
            )
            .await
        {
            return match e {
                dao::DaoError::Conflict(_) => {
                    let fresh = dao.get_match(&match_id).await.map_err(dao_internal)?;
                    let (kind, message) = fresh
                        .as_ref()
                        .and_then(|agg| match agg.match_.open_join.as_ref() {
                            Some(scope) => open_full_reason(
                                agg,
                                request.side_id.as_deref(),
                                open_join_max_open_spots(scope),
                            ),
                            None => None,
                        })
                        .unwrap_or((ApiErrorKind::MatchFull, "this match is full"));
                    Ok(DecideJoinRequestResponse::Conflict(Json(ApiError::new(
                        kind, message,
                    ))))
                }
                other => Err(dao_internal(other)),
            };
        }

        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;
        Ok(DecideJoinRequestResponse::Ok)
    }

    /// Decline a pending join request.
    ///
    /// Match-admin only. A soft status update — same convention as
    /// revoking a join link.
    #[oai(
        path = "/matches/:match_id/join-requests/:user_id/decline",
        method = "post",
        operation_id = "decline_join_request"
    )]
    async fn decline_join_request(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
    ) -> Result<DecideJoinRequestResponse> {
        let uid = require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(DecideJoinRequestResponse::NotFound(Json(ApiError::new(
                    ApiErrorKind::NotFound,
                    "match not found",
                ))));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(DecideJoinRequestResponse::Forbidden(Json(ApiError::new(
                ApiErrorKind::Forbidden,
                "only a match admin can decide a join request",
            ))));
        }

        match dao
            .decline_join_request(&match_id, &user_id, &uid, &now_iso())
            .await
        {
            Ok(()) => Ok(DecideJoinRequestResponse::Ok),
            Err(dao::DaoError::Conflict(msg)) => Ok(DecideJoinRequestResponse::Conflict(Json(
                ApiError::new(ApiErrorKind::AlreadyOnRoster, msg),
            ))),
            Err(other) => Err(dao_internal(other)),
        }
    }
}
