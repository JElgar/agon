use crate::access::{AuthSchema, require_uid};
use crate::joining::{
    JoinScope, caller_team_join_sides, full_reason, join_scope_from_link, resolve_join_target,
    waitlist_entry_response, waitlist_position,
};
use crate::mapping::dao_internal;
use crate::membership;
use crate::models::{RosterConflict, RosterConflictKind, WaitlistEntry};
use crate::permissions::{caller_is_match_admin, caller_is_participant};
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

#[derive(ApiResponse)]
enum ListWaitlistResponse {
    #[oai(status = 200)]
    Entries(Json<Vec<WaitlistEntry>>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Join a match's waitlist — via the same join-link token / team self-join
/// eligibility `POST /matches/:match_id/join` resolves a side from
/// (`JoinMatchInput`'s fields, reused as-is), but with no capacity check:
/// the whole point is queueing for a spot that isn't free right now. If the
/// caller has a pending invitation to this match, that invitation is
/// accepted in the same step (so it isn't left dangling, and they aren't
/// asked to respond separately) and `token`/`side_id` are ignored in favor
/// of the invitation's own side.
#[derive(ApiResponse)]
enum WaitlistJoinResponse {
    #[oai(status = 201)]
    Entry(Json<WaitlistEntry>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is already on the match's roster, or already on its
    /// waitlist.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

#[derive(ApiResponse)]
enum LeaveWaitlistResponse {
    /// The caller is no longer on the waitlist (or wasn't to begin with —
    /// leaving is idempotent, same as `POST /matches/:match_id/leave`).
    #[oai(status = 204)]
    Ok,

    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Move a waitlisted player into a real roster spot — admin-only, and only
/// if one is actually free: a cap is usually the number a pitch was booked
/// for, so raising it (rather than moving someone in past it) is the
/// organiser's call. Nobody is promoted automatically; this is always a
/// manual pick.
#[derive(ApiResponse)]
enum MoveInFromWaitlistResponse {
    /// Moved in; the match/side headcounts already reflect it.
    #[oai(status = 204)]
    Ok,

    /// The match is ranked and the waiting player hasn't opted in to its
    /// sport's ladder. Nobody can opt in on someone else's behalf, so this
    /// isn't the consent 422 the joining endpoints answer. Switching a match
    /// to ranked already refuses while anyone waiting isn't opted in, so this
    /// is the backstop for a waitlist join that raced that switch, or one
    /// from before ranked matches asked for consent at all. The way
    /// round it goes through the player: remove the entry and invite them, and
    /// they consent when they accept.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// No free spot — see `RosterConflict::kind`.
    #[oai(status = 409)]
    Conflict(Json<RosterConflict>),
}

pub(super) struct WaitlistApi;

#[OpenApi]
impl WaitlistApi {
    /// Join a match's waitlist.
    ///
    /// Queue for a spot on a match/side that isn't free right now — see
    /// `WaitlistJoinResponse`'s doc comment.
    #[oai(
        path = "/matches/:match_id/waitlist/join",
        method = "post",
        operation_id = "waitlist_join"
    )]
    async fn waitlist_join(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<membership::JoinMatchInput>,
    ) -> Result<WaitlistJoinResponse> {
        info!("Joining match {match_id}'s waitlist");
        let uid = require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(WaitlistJoinResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };

        if caller_is_participant(&agg.players, &uid) {
            return Ok(WaitlistJoinResponse::Conflict(PlainText(
                "you're already on this match's roster".into(),
            )));
        }

        let now = now_iso();

        // A pending invitation to this match is accepted in the same step,
        // onto the invitation's own side — a token/side_id in the input is
        // only relevant for the self-serve path below.
        let pending_invite = agg.players.iter().find(|p| {
            p.user_id.as_deref() == Some(uid.as_str())
                && p.invitation
                    .as_ref()
                    .is_some_and(|inv| inv.status == "pending")
        });
        let entry = if let Some(player) = pending_invite {
            let invitation_id = player
                .invitation
                .as_ref()
                .expect("just matched Some")
                .id
                .clone();
            let entry = dao::records::MatchWaitlistEntryRecord {
                user_id: uid.clone(),
                side_id: player.side_id.clone(),
                waitlisted_at: now.clone(),
                invitation_id: Some(invitation_id.clone()),
            };
            match dao
                .accept_invitation_onto_waitlist_tx(&invitation_id, &uid, &now, &now, &entry)
                .await
            {
                Ok(_) => entry,
                Err(dao::DaoError::NotFound(_)) => {
                    return Ok(WaitlistJoinResponse::NotFound(PlainText(
                        "invitation not found".into(),
                    )));
                }
                Err(dao::DaoError::Conflict(msg)) => {
                    return Ok(WaitlistJoinResponse::Conflict(PlainText(msg)));
                }
                Err(e) => return Err(dao_internal(e)),
            }
        } else {
            // Self-serve: the same join-link / team-eligibility scope
            // resolution `join_match` uses, minus the capacity check.
            let scope = match &input.token {
                Some(token) => {
                    let link = match dao
                        .get_join_link_by_token(token)
                        .await
                        .map_err(dao_internal)?
                    {
                        Some(l) if l.revoked_at.is_none() => l,
                        _ => {
                            return Ok(WaitlistJoinResponse::NotFound(PlainText(
                                "join link not found".into(),
                            )));
                        }
                    };
                    match &link.context {
                        dao::records::InvitationContextRecord::Match { match_id: m, .. }
                            if m == &match_id => {}
                        _ => {
                            return Ok(WaitlistJoinResponse::NotFound(PlainText(
                                "join link not found".into(),
                            )));
                        }
                    }
                    join_scope_from_link(&link, agg.match_.allow_unassigned)
                }
                None => {
                    let eligible = caller_team_join_sides(dao, &agg, &uid).await?;
                    if eligible.is_empty() {
                        return Ok(WaitlistJoinResponse::ValidationError(PlainText(
                            "you're not eligible to join this match directly — ask for a join \
                             link or invite instead"
                                .into(),
                        )));
                    }
                    JoinScope {
                        allowed_side_ids: Some(eligible),
                        allow_unassigned: agg.match_.allow_unassigned,
                    }
                }
            };
            let target_side_id =
                match resolve_join_target(&scope, input.side_id.as_deref(), &agg.sides) {
                    Ok(t) => t,
                    Err(msg) => return Ok(WaitlistJoinResponse::ValidationError(PlainText(msg))),
                };

            let entry = dao::records::MatchWaitlistEntryRecord {
                user_id: uid.clone(),
                side_id: target_side_id,
                waitlisted_at: now.clone(),
                invitation_id: None,
            };
            match dao.waitlist_join_tx(&match_id, &entry).await {
                Ok(()) => entry,
                Err(dao::DaoError::Conflict(msg)) => {
                    return Ok(WaitlistJoinResponse::Conflict(PlainText(msg)));
                }
                Err(e) => return Err(dao_internal(e)),
            }
        };

        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;

        let entries = dao.list_waitlist(&match_id).await.map_err(dao_internal)?;
        let position = waitlist_position(&entry, &entries);
        let users = dao
            .batch_get_users(std::slice::from_ref(&uid))
            .await
            .map_err(dao_internal)?;
        Ok(WaitlistJoinResponse::Entry(Json(waitlist_entry_response(
            &entry, position, &users,
        ))))
    }

    /// List a match's waitlist, longest-waiting first.
    #[oai(
        path = "/matches/:match_id/waitlist",
        method = "get",
        operation_id = "get_waitlist"
    )]
    async fn get_waitlist(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ListWaitlistResponse> {
        require_uid(dao, &jwt_data).await?;
        if dao
            .get_match(&match_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListWaitlistResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        }
        let entries = dao.list_waitlist(&match_id).await.map_err(dao_internal)?;
        let user_ids: Vec<String> = entries.iter().map(|e| e.user_id.clone()).collect();
        let users = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;
        let out = entries
            .iter()
            .map(|e| waitlist_entry_response(e, waitlist_position(e, &entries), &users))
            .collect();
        Ok(ListWaitlistResponse::Entries(Json(out)))
    }

    /// Leave a match's waitlist.
    ///
    /// The waiting player themselves, or a match admin, may cancel a
    /// waitlist entry. Idempotent, same as `POST /matches/:match_id/leave`.
    #[oai(
        path = "/matches/:match_id/waitlist/:user_id",
        method = "delete",
        operation_id = "leave_waitlist"
    )]
    async fn leave_waitlist(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
    ) -> Result<LeaveWaitlistResponse> {
        let uid = require_uid(dao, &jwt_data).await?;

        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(LeaveWaitlistResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        };
        if uid != user_id && !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(LeaveWaitlistResponse::Forbidden(PlainText(
                "only the waiting player or a match admin can remove a waitlist entry".into(),
            )));
        }

        dao.leave_waitlist(&match_id, &user_id)
            .await
            .map_err(dao_internal)?;
        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;
        Ok(LeaveWaitlistResponse::Ok)
    }

    /// Move a waitlisted player into a real roster spot.
    ///
    /// Admin-only, and only if one is actually free — see
    /// `MoveInFromWaitlistResponse`'s doc comment.
    #[oai(
        path = "/matches/:match_id/waitlist/:user_id/move-in",
        method = "post",
        operation_id = "move_in_from_waitlist"
    )]
    async fn move_in_from_waitlist(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
    ) -> Result<MoveInFromWaitlistResponse> {
        let uid = require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(MoveInFromWaitlistResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(MoveInFromWaitlistResponse::Forbidden(PlainText(
                "only a match admin can move someone in off the waitlist".into(),
            )));
        }
        let Some(entry) = dao
            .get_waitlist_entry(&match_id, &user_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(MoveInFromWaitlistResponse::NotFound(PlainText(
                "that user isn't on this match's waitlist".into(),
            )));
        };

        if let Some((kind, message)) = full_reason(&agg, entry.side_id.as_deref()) {
            return Ok(MoveInFromWaitlistResponse::Conflict(Json(RosterConflict {
                kind,
                message: message.into(),
            })));
        }

        // Moving a waiting player into a ranked match used to be refused
        // unless they had opted in, with a profile read of its own to find
        // out — an admin can't consent for somebody else, so an unconsented
        // player stayed waiting. Nothing is gated on consent now, and a
        // waitlist entry always names an account
        // (`MatchWaitlistEntryRecord`), so the only rule that survives
        // elsewhere — no guests in a ranked match — cannot fire here. The
        // check and its read are both gone.

        // A waitlisted player never has a roster row (a pending invitee's
        // placeholder gets deleted, not linked, the moment they land on the
        // waitlist — see `Dao::accept_invitation_items`'s `onto_waitlist`
        // branch) — self-served or invite-derived, moving in always means
        // creating one fresh, atomically with leaving the waitlist (see
        // `Dao::move_in_from_waitlist_tx`; the `full_reason` check just above
        // is the precise error, this is the atomic last-moment guard, same
        // split `join_match` uses).
        let target_side = entry
            .side_id
            .as_deref()
            .and_then(|sid| agg.sides.iter().find(|s| s.side_id == sid));
        let player = dao::records::MatchPlayerRecord {
            player_id: new_id(),
            user_id: Some(entry.user_id.clone()),
            display_name: None,
            side_id: entry.side_id.clone(),
            is_member_of_team: None,
            invitation: None,
            joined_via: Some(dao::records::JoinSourceRecord::Waitlist),
        };
        if let Err(e) = dao
            .move_in_from_waitlist_tx(
                &match_id,
                &player,
                target_side.and_then(|s| s.max_players),
                agg.effective_max_players(),
                &agg.match_.starts_at,
                &now_iso(),
            )
            .await
        {
            return match e {
                dao::DaoError::Conflict(_) => {
                    Ok(MoveInFromWaitlistResponse::Conflict(Json(RosterConflict {
                        kind: RosterConflictKind::SideFull,
                        message: "no free spot".into(),
                    })))
                }
                other => Err(dao_internal(other)),
            };
        }

        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;
        Ok(MoveInFromWaitlistResponse::Ok)
    }
}
