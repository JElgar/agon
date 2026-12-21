use crate::access::{AuthSchema, require_uid};
use crate::invites::{
    AcceptConflictOutcome, build_invited_player, invitation_detail, invite_full_reason,
    invite_to_team, invited_match, reclassify_accept_conflict,
};
use crate::mapping::{
    assignable_team_role_str, dao_internal, invitation_context_match_id,
    invitation_detail_from_record, invitation_from_record, invitation_status_from_str,
    invitation_status_str,
};
use crate::match_rules::tournament_team_refusal;
use crate::membership::{
    AddInvitationsInput, Invitation, InvitationDetail, InvitationStatus, RespondByTokenInput,
    RespondToInvitationInput,
};
use crate::models::RosterConflict;
use crate::pagination::page_limit;
use crate::permissions::{
    caller_can_manage_team, caller_is_match_admin, caller_side_admin_side_id,
};
use crate::util::now_iso;
use crate::{mapping, membership};
use agon_services_core::dao;
use poem::http::StatusCode;
use poem::web::Data;
use poem::{Error, Result};
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, Object, OpenApi};
use tracing::{error, info};

/// One page of invitations (the inbox). `next_cursor` absent => end.
#[derive(Object)]
struct InvitationPage {
    items: Vec<InvitationDetail>,
    next_cursor: Option<String>,
}

#[derive(ApiResponse)]
enum RevokeInvitationResponse {
    /// The invitation was revoked (or was already gone).
    #[oai(status = 204)]
    Ok,

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is not allowed to revoke this invitation.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),
}

#[derive(ApiResponse)]
enum AddInvitationsResponse {
    #[oai(status = 200)]
    Invitations(Json<Vec<Invitation>>),

    /// The caller is not a participant in this match, so may not invite others.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The team or match being invited to was not found.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The request invites the caller to their own match.
    #[oai(status = 400)]
    BadRequest(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListInvitationsResponse {
    #[oai(status = 200)]
    Invitations(Json<InvitationPage>),
}

#[derive(ApiResponse)]
enum GetInvitationResponse {
    #[oai(status = 200)]
    Invitation(Json<InvitationDetail>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum RespondToInvitationResponse {
    #[oai(status = 200)]
    Invitation(Json<Invitation>),

    /// The invitation does not exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is not the user this invitation targets.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// Accepting a match invitation into a full match/side — the invitation
    /// is left pending. See `RosterConflict::kind` (only ever `SideFull` or
    /// `MatchFull` here); `POST /matches/:match_id/waitlist/join` accepts the
    /// invitation and queues for the spot in one step.
    #[oai(status = 409)]
    Conflict(Json<RosterConflict>),
}

#[derive(ApiResponse)]
enum RespondByTokenResponse {
    #[oai(status = 200)]
    Invitation(Json<Invitation>),

    /// No invitation matches the supplied token.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// See `RespondToInvitationResponse::Conflict`.
    #[oai(status = 409)]
    Conflict(Json<RosterConflict>),
}

pub(super) struct InvitationsApi;

#[OpenApi]
impl InvitationsApi {
    #[oai(
        path = "/matches/:match_id/invitations",
        method = "post",
        operation_id = "add_match_invitations"
    )]
    async fn add_match_invitations(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<AddInvitationsInput>,
    ) -> Result<AddInvitationsResponse> {
        info!("Inviting to match {match_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let input = input.0;

        // Match must exist.
        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(AddInvitationsResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };

        // Joining your own match goes through the join endpoint, not an invite.
        if input.invited_user_ids.contains(&uid) {
            return Ok(AddInvitationsResponse::BadRequest(PlainText(
                "you can't invite yourself to a match; join it instead".into(),
            )));
        }

        // A match admin may invite anyone, to any side (or unassigned); a
        // side admin may only invite to their own side.
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            let own_side = caller_side_admin_side_id(&agg.match_, &uid);
            if own_side.is_none() || input.side_id.as_deref() != own_side {
                return Ok(AddInvitationsResponse::Forbidden(PlainText(
                    "only a match admin, or a side admin inviting to their own side, can invite \
                     people to this match"
                        .into(),
                )));
            }
        }

        // If a side was named, it must be one of this match's sides.
        if let Some(side_id) = &input.side_id
            && !agg.sides.iter().any(|s| &s.side_id == side_id)
        {
            return Ok(AddInvitationsResponse::NotFound(PlainText(
                "side is not part of this match".into(),
            )));
        }

        // Each invitee gets both a roster slot (with an embedded invitation) and
        // a standalone invitation, exactly like a create-time invite — so they
        // show up on the match roster immediately, pre-assigned to `side_id` if
        // given. `build_invited_player` mints the ids and tokens.
        let now = now_iso();
        let invitees = input
            .invited_user_ids
            .iter()
            .map(|u| (Some(u.clone()), None))
            .chain(
                input
                    .invited_external_names
                    .iter()
                    .map(|n| (None, Some(n.clone()))),
            );

        let reserve_spot = input.reserve_spot.unwrap_or(false);
        let mut created = Vec::new();
        for (user_id, display_name) in invitees {
            let (player, invitation) = build_invited_player(
                &match_id,
                &agg.match_.name,
                &uid,
                input.side_id.clone(),
                user_id,
                display_name,
                reserve_spot,
                &now,
            );
            // A reserving invite takes a roster spot immediately, so it needs
            // the same headcount bump an ad-hoc organiser add gets — uncapped,
            // same as that add (see `Dao::add_match_player_tx`'s doc comment).
            // A non-reserving invite is unchanged: a bare put, no spot taken.
            if reserve_spot {
                dao.add_match_player_tx(&match_id, &player)
                    .await
                    .map_err(dao_internal)?;
            } else {
                dao.put_match_player(&match_id, &player)
                    .await
                    .map_err(dao_internal)?;
            }
            dao.create_invitation(&invitation)
                .await
                .map_err(dao_internal)?;
            created.push(invitation_from_record(&invitation));
        }
        // New roster slots move players onto sides — refresh each side's
        // cached roster preview (see `PATCH /matches/:match_id`'s roster
        // block for the same call).
        if !created.is_empty() {
            dao.refresh_side_roster_previews(&match_id)
                .await
                .map_err(dao_internal)?;
        }

        // Roster/player writes don't trigger the stream (only `#META` does), so
        // touch the match meta to re-run fan-out / search indexing with the new
        // roster. Re-writing `name` to its current value is a real write to the
        // item (an all-`None` update would no-op), so it emits a stream record.
        if !created.is_empty() {
            dao.update_match_meta(
                &match_id,
                Some(&agg.match_.name),
                None,
                None,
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

        Ok(AddInvitationsResponse::Invitations(Json(created)))
    }

    #[oai(
        path = "/teams/:team_id/invitations",
        method = "post",
        operation_id = "add_team_invitations"
    )]
    async fn add_team_invitations(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        input: Json<AddInvitationsInput>,
    ) -> Result<AddInvitationsResponse> {
        info!("Inviting to team {team_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(AddInvitationsResponse::Forbidden(PlainText(msg)));
        }
        let agg = match dao.get_team(&team_id).await.map_err(dao_internal)? {
            Some(agg) => agg,
            None => {
                return Ok(AddInvitationsResponse::NotFound(PlainText(
                    "team not found".into(),
                )));
            }
        };
        if !caller_can_manage_team(&agg, &uid) {
            return Ok(AddInvitationsResponse::Forbidden(PlainText(
                "only the team's owner or an admin can invite people".into(),
            )));
        }
        let role = input
            .role
            .as_ref()
            .map_or("member", assignable_team_role_str);
        let created = invite_to_team(
            dao,
            &team_id,
            &agg.team.name,
            &uid,
            &input.invited_user_ids,
            &input.invited_external_names,
            role,
        )
        .await?;
        Ok(AddInvitationsResponse::Invitations(Json(created)))
    }

    #[oai(
        path = "/users/me/invitations",
        method = "get",
        operation_id = "list_my_invitations"
    )]
    async fn list_my_invitations(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        /// Optionally filter to a single status (e.g. only `pending`).
        Query(status): Query<Option<InvitationStatus>>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListInvitationsResponse> {
        info!("Listing current user's invitations");
        let uid = require_uid(dao, &jwt_data).await?;
        let status_str = status.as_ref().map(invitation_status_str);
        let page = dao
            .list_user_invitations(&uid, status_str, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        // One batched read for the matches this page's invitations point at,
        // so each match context says whether the match is ranked as of now —
        // see `invitation_context_from_record`.
        let match_ids: Vec<String> = page
            .items
            .iter()
            .filter_map(|rec| invitation_context_match_id(&rec.context))
            .map(str::to_owned)
            .collect();
        let matches = dao
            .batch_get_match_metas(&match_ids)
            .await
            .map_err(dao_internal)?;
        let items = page
            .items
            .iter()
            .map(|rec| invitation_detail_from_record(rec, &matches))
            .collect();
        Ok(ListInvitationsResponse::Invitations(Json(InvitationPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(
        path = "/invitations/:invitation_id",
        method = "get",
        operation_id = "get_invitation"
    )]
    async fn get_invitation(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(invitation_id): Path<String>,
    ) -> Result<GetInvitationResponse> {
        info!("Getting invitation {invitation_id}");
        match dao
            .get_invitation(&invitation_id)
            .await
            .map_err(dao_internal)?
        {
            Some(rec) => Ok(GetInvitationResponse::Invitation(Json(
                invitation_detail(dao, &rec).await?,
            ))),
            None => Ok(GetInvitationResponse::NotFound(PlainText(
                "invitation not found".into(),
            ))),
        }
    }

    /// Preview an invitation by token.
    ///
    /// Preview an invitation by its bearer token. Public (no auth): the token is
    /// itself the credential, so anyone holding an invite link can see what it is
    /// an invite *to* before signing in. Used by the invite-link landing/accept
    /// flow to render context and to know which match/team to open on acceptance.
    #[oai(
        path = "/invitations/by-token/:token",
        method = "get",
        operation_id = "get_invitation_by_token"
    )]
    async fn get_invitation_by_token(
        &self,
        Data(dao): Data<&dao::Dao>,
        Path(token): Path<String>,
    ) -> Result<GetInvitationResponse> {
        info!("Getting invitation by token");
        match dao
            .get_invitation_by_token(&token)
            .await
            .map_err(dao_internal)?
        {
            Some(rec) => Ok(GetInvitationResponse::Invitation(Json(
                invitation_detail(dao, &rec).await?,
            ))),
            None => Ok(GetInvitationResponse::NotFound(PlainText(
                "invitation not found".into(),
            ))),
        }
    }

    #[oai(
        path = "/invitations/:invitation_id",
        method = "delete",
        operation_id = "revoke_invitation"
    )]
    async fn revoke_invitation(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(invitation_id): Path<String>,
    ) -> Result<RevokeInvitationResponse> {
        info!("Revoking invitation {invitation_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let rec = match dao
            .get_invitation(&invitation_id)
            .await
            .map_err(dao_internal)?
        {
            None => {
                return Ok(RevokeInvitationResponse::NotFound(PlainText(
                    "invitation not found".into(),
                )));
            }
            Some(rec) if rec.invited_by_user_id != uid => {
                return Ok(RevokeInvitationResponse::Forbidden(PlainText(
                    "only the inviter can revoke this invitation".into(),
                )));
            }
            Some(rec) => rec,
        };
        match dao.delete_invitation(&invitation_id).await {
            Ok(()) => {
                // A revoked reserving invite was holding a roster slot —
                // free it now. Best-effort: the invitation itself is already
                // gone, so a failure here leaves a stale (but harmless to
                // discover and retry) over-count rather than undoing the
                // revoke.
                let now = now_iso();
                if let Err(e) = dao.release_reserved_match_slot(&rec, &now).await {
                    error!(
                        "Failed to release reserved slot for revoked invitation {invitation_id}: {e}"
                    );
                } else if let dao::records::InvitationContextRecord::Match { match_id, .. } =
                    &rec.context
                    && let Err(e) = dao.refresh_side_roster_previews(match_id).await
                {
                    error!(
                        "Failed to refresh roster previews after revoking invitation {invitation_id}: {e}"
                    );
                }
                Ok(RevokeInvitationResponse::Ok)
            }
            // Revoked by a concurrent request between the check above and here.
            Err(dao::DaoError::NotFound(_)) => Ok(RevokeInvitationResponse::NotFound(PlainText(
                "invitation not found".into(),
            ))),
            Err(e) => Err(dao_internal(e)),
        }
    }

    #[oai(
        path = "/invitations/:invitation_id/respond",
        method = "post",
        operation_id = "respond_to_invitation"
    )]
    async fn respond_to_invitation(
        &self,
        AuthSchema(jwt_data): AuthSchema,
        Path(invitation_id): Path<String>,
        Data(dao): Data<&dao::Dao>,
        input: Json<RespondToInvitationInput>,
    ) -> Result<RespondToInvitationResponse> {
        info!(
            "Responding to invitation {invitation_id}: {:?}",
            input.response
        );

        let uid = require_uid(dao, &jwt_data).await?;
        let rec = match dao
            .get_invitation(&invitation_id)
            .await
            .map_err(dao_internal)?
        {
            Some(r) => r,
            None => {
                return Ok(RespondToInvitationResponse::NotFound(PlainText(
                    "invitation not found".into(),
                )));
            }
        };
        // Only the targeted user may respond (user-kind invitation).
        if rec.invited_user_id.as_deref() != Some(uid.as_str()) {
            return Ok(RespondToInvitationResponse::Forbidden(PlainText(
                "this invitation is not addressed to you".into(),
            )));
        }

        let responded_at = now_iso();
        let status = match input.0.response {
            // Accept synchronously and atomically: bind the accepter to the
            // invitation, link the roster entry, and (match) write the accepter's
            // own feed row so the game is on their feed immediately. Follower
            // fan-out + notification happen async off the resulting stream event.
            membership::InvitationResponse::Accepted => {
                // One read of the match as it is now serves both checks below.
                let invited = invited_match(dao, &rec).await?;
                if let Some((kind, message)) = invited
                    .as_ref()
                    .and_then(|agg| invite_full_reason(agg, &rec))
                {
                    return Ok(RespondToInvitationResponse::Conflict(Json(
                        RosterConflict {
                            kind,
                            message: message.into(),
                        },
                    )));
                }
                let match_id = match dao
                    .accept_invitation_tx(&invitation_id, &uid, &responded_at, &responded_at)
                    .await
                {
                    Ok(match_id) => match_id,
                    Err(dao::DaoError::NotFound(_)) => {
                        return Err(Error::from_string("not found", StatusCode::NOT_FOUND));
                    }
                    Err(dao::DaoError::Conflict(_)) => {
                        return match reclassify_accept_conflict(dao, &invitation_id).await? {
                            AcceptConflictOutcome::NotFound => {
                                Err(Error::from_string("not found", StatusCode::NOT_FOUND))
                            }
                            AcceptConflictOutcome::Conflict(kind, message) => Ok(
                                RespondToInvitationResponse::Conflict(Json(RosterConflict {
                                    kind,
                                    message: message.into(),
                                })),
                            ),
                        };
                    }
                    Err(other) => return Err(dao_internal(other)),
                };
                // Accepting takes a roster spot — recompute the match's
                // headcounts from the now-accepted roster entry (see
                // `Dao::refresh_side_roster_previews`).
                if let Some(match_id) = match_id {
                    dao.refresh_side_roster_previews(&match_id)
                        .await
                        .map_err(dao_internal)?;
                }
                "accepted"
            }
            membership::InvitationResponse::Declined => {
                dao.respond_to_invitation(
                    &invitation_id,
                    "declined",
                    &responded_at,
                    &rec.invited_at,
                    true, // has a user inbox (GSI1) to realign
                )
                .await
                .map_err(|e| match e {
                    dao::DaoError::NotFound(_) => {
                        Error::from_string("not found", StatusCode::NOT_FOUND)
                    }
                    other => dao_internal(other),
                })?;
                // A declined reserving invite was holding a roster slot —
                // free it now. Best-effort, same as the notification flip
                // below: the decline itself already succeeded.
                if let Err(e) = dao.release_reserved_match_slot(&rec, &responded_at).await {
                    error!(
                        "Failed to release reserved slot for declined invitation {invitation_id}: {e}"
                    );
                } else if let dao::records::InvitationContextRecord::Match { match_id, .. } =
                    &rec.context
                    && let Err(e) = dao.refresh_side_roster_previews(match_id).await
                {
                    error!(
                        "Failed to refresh roster previews after declining invitation {invitation_id}: {e}"
                    );
                }
                "declined"
            }
        };

        // Best-effort: flip the invitee's own notification so the feed stops
        // offering Confirm/Decline for it. Never fails the response itself —
        // worst case the row keeps showing the (now stale) buttons, same as
        // before this existed.
        if let Err(e) = dao
            .mark_invitation_notification_actioned(&uid, &invitation_id, status)
            .await
        {
            error!(
                "Failed to mark invitation notification {invitation_id} actioned for {uid}: {e}"
            );
        }

        let mut invitation = invitation_from_record(&rec);
        invitation.status = invitation_status_from_str(status);
        invitation.responded_at = Some(mapping::parse_ts(&responded_at));
        Ok(RespondToInvitationResponse::Invitation(Json(invitation)))
    }

    #[oai(
        path = "/invitations/respond-by-token",
        method = "post",
        operation_id = "respond_to_invitation_by_token"
    )]
    async fn respond_to_invitation_by_token(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<RespondByTokenInput>,
    ) -> Result<RespondByTokenResponse> {
        info!("Responding to invitation by token: {:?}", input.response);
        let input = input.0;

        // The caller (holder of the invite link) becomes the accepting account.
        // Resolving their uid is what lets a bare-token invite be linked to a
        // real user — without it the acceptance can't be attributed and never
        // reaches the roster / feed / stats.
        let uid = require_uid(dao, &jwt_data).await?;

        let rec = match dao
            .get_invitation_by_token(&input.invite_token)
            .await
            .map_err(dao_internal)?
        {
            Some(r) => r,
            None => {
                return Ok(RespondByTokenResponse::NotFound(PlainText(
                    "no invitation matches that token".into(),
                )));
            }
        };

        let responded_at = now_iso();
        let status = match input.response {
            // Accept synchronously: bind this account onto the (previously
            // userless) token invitation, link the roster entry, and write the
            // accepter's own feed row. Follower fan-out follows async.
            membership::InvitationResponse::Accepted => {
                // As in `respond_to_invitation`. A token invitation is how an
                // external gets into a match, and this is where they stop being
                // one, so this is also the check that keeps players without an
                // account out of a ranked match's spots: whoever accepts has an
                // account, and consents here.
                let invited = invited_match(dao, &rec).await?;
                if let Some((kind, message)) = invited
                    .as_ref()
                    .and_then(|agg| invite_full_reason(agg, &rec))
                {
                    return Ok(RespondByTokenResponse::Conflict(Json(RosterConflict {
                        kind,
                        message: message.into(),
                    })));
                }
                let match_id = match dao
                    .accept_invitation_tx(&rec.id, &uid, &responded_at, &responded_at)
                    .await
                {
                    Ok(match_id) => match_id,
                    Err(dao::DaoError::NotFound(_)) => {
                        return Err(Error::from_string("not found", StatusCode::NOT_FOUND));
                    }
                    Err(dao::DaoError::Conflict(_)) => {
                        return match reclassify_accept_conflict(dao, &rec.id).await? {
                            AcceptConflictOutcome::NotFound => {
                                Err(Error::from_string("not found", StatusCode::NOT_FOUND))
                            }
                            AcceptConflictOutcome::Conflict(kind, message) => {
                                Ok(RespondByTokenResponse::Conflict(Json(RosterConflict {
                                    kind,
                                    message: message.into(),
                                })))
                            }
                        };
                    }
                    Err(other) => return Err(dao_internal(other)),
                };
                // Accepting takes a roster spot — recompute the match's
                // headcounts from the now-accepted roster entry (see
                // `Dao::refresh_side_roster_previews`).
                if let Some(match_id) = match_id {
                    dao.refresh_side_roster_previews(&match_id)
                        .await
                        .map_err(dao_internal)?;
                }
                "accepted"
            }
            membership::InvitationResponse::Declined => {
                dao.respond_to_invitation(
                    &rec.id,
                    "declined",
                    &responded_at,
                    &rec.invited_at,
                    false,
                )
                .await
                .map_err(|e| match e {
                    dao::DaoError::NotFound(_) => {
                        Error::from_string("not found", StatusCode::NOT_FOUND)
                    }
                    other => dao_internal(other),
                })?;
                // As in `respond_to_invitation`: free a reserved slot the
                // decline just gave up, best-effort.
                if let Err(e) = dao.release_reserved_match_slot(&rec, &responded_at).await {
                    error!(
                        "Failed to release reserved slot for declined invitation {}: {e}",
                        rec.id
                    );
                } else if let dao::records::InvitationContextRecord::Match { match_id, .. } =
                    &rec.context
                    && let Err(e) = dao.refresh_side_roster_previews(match_id).await
                {
                    error!(
                        "Failed to refresh roster previews after declining invitation {}: {e}",
                        rec.id
                    );
                }
                "declined"
            }
        };

        let mut invitation = invitation_from_record(&rec);
        invitation.status = invitation_status_from_str(status);
        invitation.responded_at = Some(mapping::parse_ts(&responded_at));
        Ok(RespondByTokenResponse::Invitation(Json(invitation)))
    }
}
