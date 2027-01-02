//! Teams as match sides and tournament entrants. Whoever adds a team they
//! admin adds it straight away; otherwise the team's own admins get an invite
//! to accept or decline, listed in the team's invites inbox and sent to them
//! as a notification.

use crate::access::{AuthSchema, require_uid};
use crate::mapping::{dao_internal, team_invite_from_record, tournament_entry_from_record};
use crate::match_rules::tournament_team_refusal;
use crate::models::{
    AddTeamResult, AddTournamentTeamInput, SetMatchSideTeamInput, TeamAddOutcome, TeamInvite,
    TeamInvitePage,
};
use crate::pagination::page_limit;
use crate::permissions::{
    caller_can_manage_team, caller_is_match_admin, caller_is_tournament_admin,
};
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use agon_services_core::dao::records::{
    TeamInviteRecord, TeamInviteTargetRecord, TournamentEntryAudienceRecord, TournamentEntryRecord,
    TournamentSeedingRecord,
};
use agon_services_core::dao::team_invite::TeamInviteOutcome;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

/// A fresh pending invite from `uid` to `team`.
pub(crate) fn new_team_invite(
    team: &dao::records::TeamRecord,
    target: TeamInviteTargetRecord,
    uid: &str,
) -> TeamInviteRecord {
    TeamInviteRecord {
        id: new_id(),
        team_id: team.id.clone(),
        team_name: team.name.clone(),
        target,
        status: "pending".into(),
        invited_by_user_id: uid.to_string(),
        invited_at: now_iso(),
        responded_by_user_id: None,
        responded_at: None,
    }
}

/// Whether a tournament already has a pending invite out to `team_id`.
pub(crate) async fn tournament_has_pending_team_invite(
    dao: &dao::Dao,
    tournament_id: &str,
    team_id: &str,
) -> Result<bool> {
    Ok(dao
        .list_target_team_invites(tournament_id)
        .await
        .map_err(dao_internal)?
        .iter()
        .any(|i| i.team_id == team_id && i.status == "pending"))
}

#[derive(ApiResponse)]
enum SetMatchSideTeamResponse {
    #[oai(status = 200)]
    Ok(Json<AddTeamResult>),

    /// The match is part of a tournament, or already finished, or the team
    /// is a tournament squad.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't an owner or admin of the match.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The match, side or team doesn't exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The side already has a team or a pending team invite.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

#[derive(ApiResponse)]
enum AddTournamentTeamResponse {
    #[oai(status = 200)]
    Ok(Json<AddTeamResult>),

    /// Not a teams tournament, not `open`, full, missing a seed, or the team
    /// is a tournament squad.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't an owner or admin of the tournament.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The tournament or team doesn't exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The team is already entered, or already has a pending invite.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListTeamInvitesResponse {
    #[oai(status = 200)]
    Ok(Json<TeamInvitePage>),

    /// The caller isn't an owner or admin of the team.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListTargetTeamInvitesResponse {
    #[oai(status = 200)]
    Ok(Json<Vec<TeamInvite>>),

    /// The caller isn't an owner or admin of the match or tournament.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum AnswerTeamInviteResponse {
    #[oai(status = 200)]
    Ok(Json<TeamInvite>),

    /// The invite can't be accepted any more: the tournament has started or
    /// is full.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller can't answer (or cancel) this invite.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The invite was already answered, or the team is already entered.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

pub(super) struct TeamInvitesApi;

#[OpenApi]
impl TeamInvitesApi {
    /// Put a team on a match side that has none. If the caller owns or
    /// admins the team it's linked straight away; otherwise the team's admins
    /// get an invite, and the side shows as waiting on that team
    /// (`MatchSide.invited_team_id`) until they answer. Match owners/admins
    /// only, and not for a tournament's matches.
    #[oai(path = "/matches/:match_id/sides/:side_id/team", method = "put")]
    async fn set_match_side_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(side_id): Path<String>,
        input: Json<SetMatchSideTeamInput>,
    ) -> Result<SetMatchSideTeamResponse> {
        info!(
            "Setting team {} on match {match_id} side {side_id}",
            input.team_id
        );
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(SetMatchSideTeamResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(SetMatchSideTeamResponse::Forbidden(PlainText(
                "only the match's owner or an admin can add a team".into(),
            )));
        }
        if agg.match_.tournament_id.is_some() {
            return Ok(SetMatchSideTeamResponse::ValidationError(PlainText(
                "a tournament match's sides come from the tournament".into(),
            )));
        }
        if agg.match_.status == "completed" {
            return Ok(SetMatchSideTeamResponse::ValidationError(PlainText(
                "the match has finished".into(),
            )));
        }
        let Some(side) = agg.sides.iter().find(|s| s.side_id == side_id) else {
            return Ok(SetMatchSideTeamResponse::NotFound(PlainText(
                "side not found".into(),
            )));
        };
        if side.team_id.is_some() || side.invited_team_id.is_some() {
            return Ok(SetMatchSideTeamResponse::Conflict(PlainText(
                "that side already has a team or a pending team invite".into(),
            )));
        }
        if let Some(msg) = tournament_team_refusal(dao, &input.team_id).await? {
            return Ok(SetMatchSideTeamResponse::ValidationError(PlainText(msg)));
        }
        let Some(team) = dao.get_team(&input.team_id).await.map_err(dao_internal)? else {
            return Ok(SetMatchSideTeamResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };

        if caller_can_manage_team(&team, &uid) {
            let shared = agg.sides.iter().any(|s| {
                s.side_id != side_id && s.team_id.as_deref() == Some(input.team_id.as_str())
            });
            return match dao
                .link_match_side_team(&match_id, &side_id, &input.team_id, shared)
                .await
            {
                Ok(()) => Ok(SetMatchSideTeamResponse::Ok(Json(AddTeamResult {
                    outcome: TeamAddOutcome::Added,
                    invite: None,
                    entry: None,
                }))),
                Err(dao::DaoError::Conflict(msg)) => {
                    Ok(SetMatchSideTeamResponse::Conflict(PlainText(msg)))
                }
                Err(e) => Err(dao_internal(e)),
            };
        }

        let invite = new_team_invite(
            &team.team,
            TeamInviteTargetRecord::MatchSide {
                match_id: match_id.clone(),
                match_name: agg.match_.name.clone(),
                side_id: side_id.clone(),
            },
            &uid,
        );
        match dao.create_team_invite(&invite, true).await {
            Ok(()) => Ok(SetMatchSideTeamResponse::Ok(Json(AddTeamResult {
                outcome: TeamAddOutcome::Invited,
                invite: Some(team_invite_from_record(&invite)),
                entry: None,
            }))),
            Err(dao::DaoError::Conflict(msg)) => {
                Ok(SetMatchSideTeamResponse::Conflict(PlainText(msg)))
            }
            Err(e) => Err(dao_internal(e)),
        }
    }

    /// Enter a team into a teams tournament. If the caller owns or admins the
    /// team it's entered straight away; otherwise the team's admins get an
    /// invite, and it enters when one of them accepts. Tournament
    /// owners/admins only, while the tournament is `open`.
    #[oai(path = "/tournaments/:tournament_id/teams", method = "post")]
    async fn add_tournament_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        input: Json<AddTournamentTeamInput>,
    ) -> Result<AddTournamentTeamResponse> {
        info!(
            "Adding team {} to tournament {tournament_id}",
            input.team_id
        );
        let input = input.0;
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(AddTournamentTeamResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(AddTournamentTeamResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can add teams".into(),
            )));
        }
        if tournament.entry_audience != TournamentEntryAudienceRecord::Teams {
            return Ok(AddTournamentTeamResponse::ValidationError(PlainText(
                "this tournament's entrants are players, not teams".into(),
            )));
        }
        if tournament.status != "open" {
            return Ok(AddTournamentTeamResponse::ValidationError(PlainText(
                format!("tournament is `{}`, not `open`", tournament.status),
            )));
        }
        if tournament.seeding == TournamentSeedingRecord::Manual && input.seed.is_none() {
            return Ok(AddTournamentTeamResponse::ValidationError(PlainText(
                "this tournament uses manual seeding — seed is required".into(),
            )));
        }
        if let Some(max) = tournament.max_teams
            && tournament.entry_count >= max as u64
        {
            return Ok(AddTournamentTeamResponse::ValidationError(PlainText(
                format!("tournament is already full ({max} entries)"),
            )));
        }
        let Some(team) = dao.get_team(&input.team_id).await.map_err(dao_internal)? else {
            return Ok(AddTournamentTeamResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if team.team.is_tournament_team() {
            return Ok(AddTournamentTeamResponse::ValidationError(PlainText(
                "a tournament squad's team can't enter another tournament".into(),
            )));
        }
        if dao
            .get_tournament_entry(&tournament_id, &input.team_id)
            .await
            .map_err(dao_internal)?
            .is_some()
        {
            return Ok(AddTournamentTeamResponse::Conflict(PlainText(
                "that team is already entered".into(),
            )));
        }
        if tournament_has_pending_team_invite(dao, &tournament_id, &input.team_id).await? {
            return Ok(AddTournamentTeamResponse::Conflict(PlainText(
                "that team has already been invited".into(),
            )));
        }

        if caller_can_manage_team(&team, &uid) {
            let entry = TournamentEntryRecord {
                tournament_id: tournament_id.clone(),
                entrant_id: input.team_id.clone(),
                status: "accepted".into(),
                seed: input.seed,
                squad: None,
                display_name: None,
                added_by_user_id: uid,
                joined_via: None,
                created_at: now_iso(),
            };
            return match dao.create_tournament_entry(&entry).await {
                Ok(()) => Ok(AddTournamentTeamResponse::Ok(Json(AddTeamResult {
                    outcome: TeamAddOutcome::Added,
                    invite: None,
                    entry: Some(tournament_entry_from_record(&entry)),
                }))),
                Err(dao::DaoError::Conflict(msg)) => {
                    Ok(AddTournamentTeamResponse::Conflict(PlainText(msg)))
                }
                Err(e) => Err(dao_internal(e)),
            };
        }

        let invite = new_team_invite(
            &team.team,
            TeamInviteTargetRecord::Tournament {
                tournament_id: tournament_id.clone(),
                tournament_name: tournament.name.clone(),
                seed: input.seed,
            },
            &uid,
        );
        dao.create_team_invite(&invite, false)
            .await
            .map_err(dao_internal)?;
        Ok(AddTournamentTeamResponse::Ok(Json(AddTeamResult {
            outcome: TeamAddOutcome::Invited,
            invite: Some(team_invite_from_record(&invite)),
            entry: None,
        })))
    }

    /// The team invites a match has sent, newest first. Match owners/admins
    /// only.
    #[oai(path = "/matches/:match_id/team-invites", method = "get")]
    async fn list_match_team_invites(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ListTargetTeamInvitesResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(ListTargetTeamInvitesResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(ListTargetTeamInvitesResponse::Forbidden(PlainText(
                "only the match's owner or an admin can see its team invites".into(),
            )));
        }
        let invites = dao
            .list_target_team_invites(&match_id)
            .await
            .map_err(dao_internal)?;
        Ok(ListTargetTeamInvitesResponse::Ok(Json(
            invites.iter().map(team_invite_from_record).collect(),
        )))
    }

    /// The team invites a tournament has sent, newest first. Tournament
    /// owners/admins only.
    #[oai(path = "/tournaments/:tournament_id/team-invites", method = "get")]
    async fn list_tournament_team_invites(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<ListTargetTeamInvitesResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(ListTargetTeamInvitesResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(ListTargetTeamInvitesResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can see its team invites".into(),
            )));
        }
        let invites = dao
            .list_target_team_invites(&tournament_id)
            .await
            .map_err(dao_internal)?;
        Ok(ListTargetTeamInvitesResponse::Ok(Json(
            invites.iter().map(team_invite_from_record).collect(),
        )))
    }

    /// A team's invites to matches and tournaments, newest first. Team
    /// owners/admins only.
    #[oai(path = "/teams/:team_id/invites", method = "get")]
    async fn list_team_invites(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        /// Only invites still waiting on an answer.
        #[oai(default)]
        pending_only: Query<bool>,
        cursor: Query<Option<String>>,
        limit: Query<Option<u32>>,
    ) -> Result<ListTeamInvitesResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(team) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(ListTeamInvitesResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_can_manage_team(&team, &uid) {
            return Ok(ListTeamInvitesResponse::Forbidden(PlainText(
                "only the team's owner or an admin can see its invites".into(),
            )));
        }
        let page = dao
            .list_team_invites(
                &team_id,
                pending_only.0,
                cursor.0.as_deref(),
                page_limit(limit.0),
            )
            .await
            .map_err(dao_internal)?;
        Ok(ListTeamInvitesResponse::Ok(Json(TeamInvitePage {
            items: page.items.iter().map(team_invite_from_record).collect(),
            next_cursor: page.next_cursor,
        })))
    }

    /// Accept a team invite: the team becomes the match side, or enters the
    /// tournament. Owners/admins of the invited team only.
    #[oai(path = "/team-invites/:invite_id/accept", method = "post")]
    async fn accept_team_invite(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(invite_id): Path<String>,
    ) -> Result<AnswerTeamInviteResponse> {
        info!("Accepting team invite {invite_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let inv = match load_invite_for_team_admin(dao, &invite_id, &uid).await? {
            Ok(inv) => inv,
            Err(resp) => return Ok(resp),
        };

        let mut entry: Option<TournamentEntryRecord> = None;
        let mut keep_side_label = false;
        match &inv.target {
            TeamInviteTargetRecord::MatchSide {
                match_id, side_id, ..
            } => {
                let Some(agg) = dao.get_match(match_id).await.map_err(dao_internal)? else {
                    return Ok(AnswerTeamInviteResponse::NotFound(PlainText(
                        "match not found".into(),
                    )));
                };
                // Two sides of the same team keep their own names and colours
                // to tell them apart.
                keep_side_label = agg.sides.iter().any(|s| {
                    s.side_id != *side_id
                        && (s.team_id.as_deref() == Some(inv.team_id.as_str())
                            || s.invited_team_id.as_deref() == Some(inv.team_id.as_str()))
                });
            }
            TeamInviteTargetRecord::Tournament {
                tournament_id,
                seed,
                ..
            } => {
                let Some(tournament) = dao
                    .get_tournament(tournament_id)
                    .await
                    .map_err(dao_internal)?
                else {
                    return Ok(AnswerTeamInviteResponse::NotFound(PlainText(
                        "tournament not found".into(),
                    )));
                };
                if tournament.status != "open" {
                    return Ok(AnswerTeamInviteResponse::ValidationError(PlainText(
                        "the tournament has already started".into(),
                    )));
                }
                if let Some(max) = tournament.max_teams
                    && tournament.entry_count >= max as u64
                {
                    return Ok(AnswerTeamInviteResponse::ValidationError(PlainText(
                        format!("the tournament is already full ({max} entries)"),
                    )));
                }
                entry = Some(TournamentEntryRecord {
                    tournament_id: tournament_id.clone(),
                    entrant_id: inv.team_id.clone(),
                    status: "accepted".into(),
                    seed: *seed,
                    squad: None,
                    display_name: None,
                    added_by_user_id: inv.invited_by_user_id.clone(),
                    joined_via: None,
                    created_at: now_iso(),
                });
            }
        }

        let now = now_iso();
        let outcome = TeamInviteOutcome::Accepted {
            keep_side_label,
            entry: entry.as_ref(),
        };
        answer(dao, inv, outcome, &uid, &now).await
    }

    /// Decline a team invite. Owners/admins of the invited team only.
    #[oai(path = "/team-invites/:invite_id/decline", method = "post")]
    async fn decline_team_invite(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(invite_id): Path<String>,
    ) -> Result<AnswerTeamInviteResponse> {
        info!("Declining team invite {invite_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let inv = match load_invite_for_team_admin(dao, &invite_id, &uid).await? {
            Ok(inv) => inv,
            Err(resp) => return Ok(resp),
        };
        let now = now_iso();
        answer(dao, inv, TeamInviteOutcome::Declined, &uid, &now).await
    }

    /// Withdraw a pending team invite. The inviter, or an owner/admin of the
    /// match or tournament it's from.
    #[oai(path = "/team-invites/:invite_id/cancel", method = "post")]
    async fn cancel_team_invite(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(invite_id): Path<String>,
    ) -> Result<AnswerTeamInviteResponse> {
        info!("Cancelling team invite {invite_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(inv) = dao
            .get_team_invite(&invite_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(AnswerTeamInviteResponse::NotFound(PlainText(
                "invite not found".into(),
            )));
        };
        let allowed = inv.invited_by_user_id == uid
            || match &inv.target {
                TeamInviteTargetRecord::MatchSide { match_id, .. } => {
                    match dao.get_match(match_id).await.map_err(dao_internal)? {
                        Some(agg) => caller_is_match_admin(dao, &agg, &uid).await?,
                        None => false,
                    }
                }
                TeamInviteTargetRecord::Tournament { tournament_id, .. } => dao
                    .get_tournament(tournament_id)
                    .await
                    .map_err(dao_internal)?
                    .is_some_and(|t| caller_is_tournament_admin(&t, &uid)),
            };
        if !allowed {
            return Ok(AnswerTeamInviteResponse::Forbidden(PlainText(
                "only whoever sent the invite, or an admin of its match or tournament, can cancel it"
                    .into(),
            )));
        }
        if inv.status != "pending" {
            return Ok(AnswerTeamInviteResponse::Conflict(PlainText(format!(
                "the invite was already {}",
                inv.status
            ))));
        }
        let now = now_iso();
        answer(dao, inv, TeamInviteOutcome::Cancelled, &uid, &now).await
    }
}

/// Load a pending invite the caller can answer as an owner/admin of its
/// team, or the response to send instead.
async fn load_invite_for_team_admin(
    dao: &dao::Dao,
    invite_id: &str,
    uid: &str,
) -> Result<std::result::Result<TeamInviteRecord, AnswerTeamInviteResponse>> {
    let Some(inv) = dao.get_team_invite(invite_id).await.map_err(dao_internal)? else {
        return Ok(Err(AnswerTeamInviteResponse::NotFound(PlainText(
            "invite not found".into(),
        ))));
    };
    let is_admin = dao
        .get_team(&inv.team_id)
        .await
        .map_err(dao_internal)?
        .is_some_and(|team| caller_can_manage_team(&team, uid));
    if !is_admin {
        return Ok(Err(AnswerTeamInviteResponse::Forbidden(PlainText(
            "only the team's owner or an admin can answer its invites".into(),
        ))));
    }
    if inv.status != "pending" {
        return Ok(Err(AnswerTeamInviteResponse::Conflict(PlainText(format!(
            "the invite was already {}",
            inv.status
        )))));
    }
    Ok(Ok(inv))
}

async fn answer(
    dao: &dao::Dao,
    inv: TeamInviteRecord,
    outcome: TeamInviteOutcome<'_>,
    uid: &str,
    now: &str,
) -> Result<AnswerTeamInviteResponse> {
    let status = match outcome {
        TeamInviteOutcome::Accepted { .. } => "accepted",
        TeamInviteOutcome::Declined => "declined",
        TeamInviteOutcome::Cancelled => "cancelled",
    };
    match dao.resolve_team_invite(&inv, outcome, uid, now).await {
        Ok(()) => {}
        Err(dao::DaoError::Conflict(msg)) => {
            return Ok(AnswerTeamInviteResponse::Conflict(PlainText(msg)));
        }
        Err(e) => return Err(dao_internal(e)),
    }
    let mut updated = inv;
    updated.status = status.into();
    updated.responded_by_user_id = Some(uid.to_string());
    updated.responded_at = Some(now.to_string());
    Ok(AnswerTeamInviteResponse::Ok(Json(team_invite_from_record(
        &updated,
    ))))
}
