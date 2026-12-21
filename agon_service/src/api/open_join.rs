use crate::access::{AuthSchema, require_uid};
use crate::mapping;
use crate::mapping::dao_internal;
use crate::membership::{OpenJoinScope, OpenJoinScopeInput, OpenJoinScopeKind, SideOpenJoinInput};
use crate::permissions::{caller_can_manage_side, caller_is_match_admin};
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};

/// Set a match's open-join scope — `PUT /matches/:match_id/open-join`.
#[derive(ApiResponse)]
enum SetOpenJoinPolicyResponse {
    #[oai(status = 200)]
    Scope(Json<OpenJoinScope>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Close a match back to invite/link/team-only — `DELETE
/// /matches/:match_id/open-join`. Idempotent.
#[derive(ApiResponse)]
enum ClearOpenJoinPolicyResponse {
    #[oai(status = 204)]
    Ok,

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Open or close one side to individual ringers — `PUT
/// /matches/:match_id/sides/:side_id/open-join`.
#[derive(ApiResponse)]
enum SetSideOpenJoinResponse {
    #[oai(status = 204)]
    Ok,

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The match doesn't exist, or the side isn't part of it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

pub(super) struct OpenJoinApi;

#[OpenApi]
impl OpenJoinApi {
    /// Set a match's open-join ("ringers") scope.
    ///
    /// Match-admin only. Replaces any existing scope wholesale — see
    /// `OpenJoinScopeInput`'s doc comment for what each mode means.
    ///
    /// Under `match_wide`, opening a match this way doesn't by itself make
    /// any side joinable: `PUT /matches/:match_id/sides/:side_id/open-join`
    /// still has to enable ringers on at least one side (or the match has to
    /// allow unassigned) for `audience: individuals`/`both` to have any
    /// effect. Under `per_side`, the same endpoint sets each side's own
    /// policy directly instead.
    #[oai(
        path = "/matches/:match_id/open-join",
        method = "put",
        operation_id = "set_open_join_policy"
    )]
    async fn set_open_join_policy(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<OpenJoinScopeInput>,
    ) -> Result<SetOpenJoinPolicyResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(SetOpenJoinPolicyResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(SetOpenJoinPolicyResponse::Forbidden(PlainText(
                "only a match admin can set the open-join scope".into(),
            )));
        }

        let record = match (input.mode, input.policy) {
            (OpenJoinScopeKind::MatchWide, Some(policy)) => {
                dao::records::OpenJoinScopeRecord::MatchWide(mapping::open_join_policy_to_record(
                    &policy,
                ))
            }
            (OpenJoinScopeKind::MatchWide, None) => {
                return Ok(SetOpenJoinPolicyResponse::ValidationError(PlainText(
                    "mode: match_wide needs a policy".into(),
                )));
            }
            (OpenJoinScopeKind::PerSide, _) => dao::records::OpenJoinScopeRecord::PerSide,
        };
        dao.set_match_open_join_policy(&match_id, Some(&record))
            .await
            .map_err(dao_internal)?;
        Ok(SetOpenJoinPolicyResponse::Scope(Json(
            mapping::open_join_scope_from_record(&record),
        )))
    }

    /// Close a match back to invite/link/team-only.
    ///
    /// Match-admin only. Idempotent — clearing an already-closed match is a
    /// no-op success. Doesn't touch any side's ringer settings or disturb
    /// anyone already seated via the open-join path; it only stops new
    /// open/ringer arrivals.
    #[oai(
        path = "/matches/:match_id/open-join",
        method = "delete",
        operation_id = "clear_open_join_policy"
    )]
    async fn clear_open_join_policy(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ClearOpenJoinPolicyResponse> {
        let uid = require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(ClearOpenJoinPolicyResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(ClearOpenJoinPolicyResponse::Forbidden(PlainText(
                "only a match admin can clear the open-join policy".into(),
            )));
        }

        dao.set_match_open_join_policy(&match_id, None)
            .await
            .map_err(dao_internal)?;
        Ok(ClearOpenJoinPolicyResponse::Ok)
    }

    /// Open or close one side to individual ringers.
    ///
    /// Match-admin only. See `SideOpenJoinInput`'s doc comment — settable
    /// independently of the match's own open-join scope, but which of
    /// `enabled`/`side_policy` applies depends on that scope (`match_wide`
    /// or `per_side`).
    #[oai(
        path = "/matches/:match_id/sides/:side_id/open-join",
        method = "put",
        operation_id = "set_side_open_join"
    )]
    async fn set_side_open_join(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(side_id): Path<String>,
        input: Json<SideOpenJoinInput>,
    ) -> Result<SetSideOpenJoinResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(SetSideOpenJoinResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_can_manage_side(dao, &agg, &side_id, &uid).await? {
            return Ok(SetSideOpenJoinResponse::Forbidden(PlainText(
                "only a match admin, or this side's own admin, can change its ringer settings"
                    .into(),
            )));
        }
        if !agg.sides.iter().any(|s| s.side_id == side_id) {
            return Ok(SetSideOpenJoinResponse::NotFound(PlainText(
                "side not found".into(),
            )));
        }

        let per_side_policy = input
            .side_policy
            .as_ref()
            .map(mapping::side_open_join_policy_to_record);
        let setting = match agg.match_.open_join.as_ref() {
            Some(dao::records::OpenJoinScopeRecord::PerSide) => {
                dao::open_join::SideOpenJoinSetting::Policy(per_side_policy.as_ref())
            }
            _ => dao::open_join::SideOpenJoinSetting::Enabled(input.enabled),
        };
        dao.set_side_open_join_settings(&match_id, &side_id, setting, input.max_open_spots)
            .await
            .map_err(dao_internal)?;
        Ok(SetSideOpenJoinResponse::Ok)
    }
}
