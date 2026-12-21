use crate::access::{AuthSchema, require_uid};
use crate::mapping::dao_internal;
use crate::membership::{MatchPlayerRole, SetMatchPlayerRoleInput, TransferMatchOwnershipInput};
use crate::permissions::{
    caller_is_match_admin, caller_is_match_owner, caller_match_authority_role,
};
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, Object, OpenApi};

#[derive(ApiResponse)]
enum TransferMatchOwnershipResponse {
    /// Ownership moved; the caller is now an admin instead.
    #[oai(status = 204)]
    Ok,

    /// The target is already the owner, or isn't an accepted player (a
    /// pending invitee, say — ownership can only go to someone who's
    /// actually joined).
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller is not the match's owner.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Promote a player to admin, or demote an admin back to a plain player.
#[derive(ApiResponse)]
enum SetMatchPlayerRoleResponse {
    /// The role was changed; the match's own `players`/`viewer_role` already
    /// reflect it on the next read.
    #[oai(status = 204)]
    Ok,

    /// Tried to set (or the target already holds) the `Owner` role — that
    /// only ever moves via `POST /matches/:match_id/transfer-ownership`.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The match doesn't exist, or the target isn't a player on it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Whole-value replace of one side's `MatchPlayerRole::SideAdmin` grants —
/// `PUT /matches/:match_id/sides/:side_id/admins`.
#[derive(Object)]
struct SetSideAdminsInput {
    /// The users who should hold `SideAdmin` over this side afterward — an
    /// empty list clears it. Replaces the side's current grants wholesale,
    /// same convention as `SideOpenJoinInput`.
    user_ids: Vec<String>,
}

#[derive(ApiResponse)]
enum SetSideAdminsResponse {
    #[oai(status = 204)]
    Ok,

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The match doesn't exist, or the side isn't part of it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

pub(super) struct MatchRolesApi;

#[OpenApi]
impl MatchRolesApi {
    /// Transfer match ownership.
    ///
    /// Transfer match ownership — owner-only, mirrors `POST
    /// /teams/:team_id/transfer-ownership` exactly. Ownership can only
    /// transfer *to* an accepted roster player (never to a non-playing
    /// organiser). `created_by_user_id` is unaffected — see its own doc
    /// comment for why it's a separate, immutable concept.
    #[oai(
        path = "/matches/:match_id/transfer-ownership",
        method = "post",
        operation_id = "transfer_match_ownership"
    )]
    async fn transfer_match_ownership(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<TransferMatchOwnershipInput>,
    ) -> Result<TransferMatchOwnershipResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(TransferMatchOwnershipResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_owner(&agg, &uid) {
            return Ok(TransferMatchOwnershipResponse::Forbidden(PlainText(
                "only the current owner can transfer ownership".into(),
            )));
        }
        let Some(to) = agg.players.iter().find(|p| p.player_id == input.player_id) else {
            return Ok(TransferMatchOwnershipResponse::NotFound(PlainText(
                "player not found".into(),
            )));
        };
        if to.user_id.as_deref() == Some(uid.as_str()) {
            return Ok(TransferMatchOwnershipResponse::ValidationError(PlainText(
                "already the owner".into(),
            )));
        }
        let to_is_accepted = to.user_id.is_some()
            && to
                .invitation
                .as_ref()
                .is_none_or(|inv| inv.status == "accepted");
        if !to_is_accepted {
            return Ok(TransferMatchOwnershipResponse::ValidationError(PlainText(
                "ownership can only go to an accepted player".into(),
            )));
        }
        // `to_is_accepted` guarantees `to.user_id` is `Some` — `authority` is
        // keyed by user id, so a transfer target always needs one.
        let to_uid = to.user_id.clone().expect("to_is_accepted checked this");

        dao.transfer_match_ownership(&match_id, &uid, &to_uid)
            .await
            .map_err(dao_internal)?;
        Ok(TransferMatchOwnershipResponse::Ok)
    }

    /// Promote a player to admin, or demote an admin back to a plain player.
    ///
    /// Match-admin only (see `caller_is_match_admin`). Can't be used to set
    /// or remove the `Owner` role, or to change the current owner's own
    /// role — `POST /matches/:match_id/transfer-ownership` is the only way
    /// either of those moves.
    #[oai(
        path = "/matches/:match_id/players/:player_id/role",
        method = "post",
        operation_id = "set_match_player_role"
    )]
    async fn set_match_player_role(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(player_id): Path<String>,
        input: Json<SetMatchPlayerRoleInput>,
    ) -> Result<SetMatchPlayerRoleResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let role = input.0.role;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(SetMatchPlayerRoleResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(SetMatchPlayerRoleResponse::Forbidden(PlainText(
                "only a match admin can change a player's role".into(),
            )));
        }
        if role == MatchPlayerRole::Owner {
            return Ok(SetMatchPlayerRoleResponse::ValidationError(PlainText(
                "transfer ownership instead of setting the owner role here".into(),
            )));
        }
        let Some(target) = agg.players.iter().find(|p| p.player_id == player_id) else {
            return Ok(SetMatchPlayerRoleResponse::NotFound(PlainText(
                "player not found".into(),
            )));
        };
        let Some(target_uid) = target.user_id.as_deref() else {
            return Ok(SetMatchPlayerRoleResponse::ValidationError(PlainText(
                "this player isn't linked to an account, so they can't hold a role".into(),
            )));
        };
        if caller_match_authority_role(&agg.match_, target_uid)
            == Some(dao::records::MatchPlayerRole::Owner)
        {
            return Ok(SetMatchPlayerRoleResponse::ValidationError(PlainText(
                "transfer ownership instead of changing the owner's role".into(),
            )));
        }

        let new_role = match role {
            MatchPlayerRole::Admin => Some(dao::records::MatchPlayerRole::Admin),
            _ => None,
        };
        dao.set_match_player_role(&match_id, target_uid, new_role)
            .await
            .map_err(dao_internal)?;
        Ok(SetMatchPlayerRoleResponse::Ok)
    }

    /// Replace the set of `MatchPlayerRole::SideAdmin` grants for one side.
    ///
    /// Match-admin only — granting the role itself isn't delegated to a
    /// side admin, unlike the side's own ringer settings and invites (see
    /// `caller_can_manage_side`). A granted user doesn't need to be on the
    /// side, or on the roster at all — see `MatchRecord::side_authority`'s
    /// doc comment.
    #[oai(
        path = "/matches/:match_id/sides/:side_id/admins",
        method = "put",
        operation_id = "set_side_admins"
    )]
    async fn set_side_admins(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(side_id): Path<String>,
        input: Json<SetSideAdminsInput>,
    ) -> Result<SetSideAdminsResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(SetSideAdminsResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(SetSideAdminsResponse::Forbidden(PlainText(
                "only a match admin can change a side's admins".into(),
            )));
        }
        if !agg.sides.iter().any(|s| s.side_id == side_id) {
            return Ok(SetSideAdminsResponse::NotFound(PlainText(
                "side not found".into(),
            )));
        }

        dao.set_side_admins(&match_id, &side_id, &input.user_ids)
            .await
            .map_err(dao_internal)?;
        Ok(SetSideAdminsResponse::Ok)
    }
}
