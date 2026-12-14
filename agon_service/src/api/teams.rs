use crate::access::{AuthSchema, require_uid};
use crate::hydrate::{batch_team_metas, hydrate_team_members};
use crate::invites::invite_to_team;
use crate::mapping::{
    assignable_team_role_str, dao_internal, match_type_tag, team_from_records,
    team_list_item_from_record, team_member_from_record, team_role_from_str,
};
use crate::match_rules::tournament_team_refusal;
use crate::media::resolve_asset_urls;
use crate::models::{MatchType, TeamMemberPage, TeamPage};
use crate::pagination::{opensearch_internal, page_limit, search_cursor, search_offset};
use crate::permissions::{caller_can_manage_team, caller_is_team_owner, caller_team_membership};
use crate::team;
use crate::team::{
    AddTeamMembersInput, CreateTeamInput, Team, TransferTeamOwnershipInput, UpdateTeamInput,
    UpdateTeamMemberRoleInput,
};
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use std::collections::HashMap;
use tracing::info;

#[derive(ApiResponse)]
enum UpdateTeamResponse {
    #[oai(status = 200)]
    Team(Json<Team>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller is neither the team's owner nor an admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum RemoveTeamMemberResponse {
    #[oai(status = 200)]
    Team(Json<Team>),

    /// The caller is neither the team's owner nor an admin, or the target is
    /// the team's owner (never removable — see the endpoint's doc comment).
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum DeleteTeamResponse {
    /// The team (and everything in its partition) is gone.
    #[oai(status = 204)]
    Ok,

    /// The caller is not the team's owner.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum UpdateTeamMemberRoleResponse {
    #[oai(status = 204)]
    Ok,

    /// The caller is neither the team's owner nor an admin, or the target is
    /// the team's owner (role is permanent — see the endpoint's doc comment).
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The team, or the membership within it, doesn't exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum LeaveTeamResponse {
    /// The caller is no longer a member.
    #[oai(status = 204)]
    Ok,

    /// The caller is the team's owner — they must transfer ownership (`POST
    /// /teams/:team_id/transfer-ownership`) before they can leave.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The team doesn't exist, or the caller isn't a member of it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum TransferTeamOwnershipResponse {
    /// Ownership moved; the caller is now an admin instead.
    #[oai(status = 204)]
    Ok,

    /// The target is already the owner, or isn't an accepted member (a
    /// pending invitee, say — ownership can only go to someone who's
    /// actually joined).
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller is not the team's owner.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The team, or the target membership, doesn't exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum CreateTeamResponse {
    #[oai(status = 200)]
    Team(Json<Team>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListTeamsResponse {
    #[oai(status = 200)]
    Teams(Json<TeamPage>),
}

#[derive(ApiResponse)]
enum GetTeamResponse {
    #[oai(status = 200)]
    Team(Json<Team>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListTeamMembersResponse {
    #[oai(status = 200)]
    Members(Json<TeamMemberPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum AddTeamMembersResponse {
    #[oai(status = 200)]
    Team(Json<Team>),

    /// The caller is neither the team's owner nor an admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// BatchGetItem returns unordered results. Preserve the source page's order
/// and skip missing records without changing how far its cursor advanced.
fn ordered_team_items(
    ids: &[String],
    teams: &HashMap<String, dao::records::TeamRecord>,
) -> Vec<team::TeamListItem> {
    ids.iter()
        .filter_map(|id| teams.get(id))
        .filter(|team| !team.is_tournament_team())
        .map(|team| team_list_item_from_record(team, false))
        .collect()
}

#[test]
fn team_page_preserves_search_order_and_skips_missing_and_squad_teams() {
    let teams = ["a", "b", "squad"].map(|id| {
        let team = dao::records::TeamRecord {
            id: id.into(),
            name: id.into(),
            created_at: String::new(),
            logo_url: None,
            invite_token: None,
            follower_count: 0,
            colour: None,
            tournament_id: (id == "squad").then(|| "t".into()),
            sports: Vec::new(),
            members_join_default: false,
        };
        (id.to_owned(), team)
    });
    let ids = ["b", "missing", "squad", "a"].map(String::from);
    let items = ordered_team_items(&ids, &HashMap::from(teams));
    assert_eq!(
        items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["b", "a"]
    );
}

pub(super) struct TeamsApi;

#[OpenApi]
impl TeamsApi {
    /// The teams the caller is a member of, paginated, each with the
    /// caller's `role`, the team's `form` and its `next_match` (those two
    /// from the stats store; left out when it's unavailable).
    #[oai(path = "/users/me/teams", method = "get")]
    async fn list_my_teams(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(stats): Data<&crate::team_stats::StatsStore>,
        AuthSchema(jwt_data): AuthSchema,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTeamsResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Listing teams for {uid}");
        let page = dao
            .list_user_teams(&uid, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;

        // Hydrate the page's team metas in one batch read and, alongside
        // it, every team's form and next match (one OpenSearch request for
        // the page, then one batch read — see `team_stats::list_overviews`;
        // `None` when the stats store fails, which leaves those fields out).
        let ids: Vec<_> = page.items.iter().map(|m| m.team_id.clone()).collect();
        let (teams, mut overviews) = tokio::try_join!(
            batch_team_metas(dao, &ids),
            crate::team_stats::list_overviews(dao, stats, &uid, &ids),
        )?;
        let roles: HashMap<&str, &str> = page
            .items
            .iter()
            .map(|m| (m.team_id.as_str(), m.role.as_str()))
            .collect();
        let mut items = ordered_team_items(&ids, &teams);
        for item in &mut items {
            item.role = roles.get(item.id.as_str()).map(|r| team_role_from_str(r));
            if let Some(o) = overviews.as_mut().and_then(|o| o.remove(&item.id)) {
                item.form = Some(o.form);
                item.next_match = o.next_match;
            }
        }
        Ok(ListTeamsResponse::Teams(Json(TeamPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    /// The teams the caller follows, paginated. Tournament squad teams are
    /// left out (they can't be followed through the team endpoints).
    #[oai(path = "/users/me/followed-teams", method = "get")]
    async fn list_my_followed_teams(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTeamsResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let page = dao
            .list_followed_teams(&uid, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let ids: Vec<String> = page.items.iter().map(|f| f.team_id.clone()).collect();
        let teams = batch_team_metas(dao, &ids).await?;
        // Follow-edge order (whatever GSI3 returns), not the batch read's.
        let mut items = ordered_team_items(&ids, &teams);
        for item in &mut items {
            item.is_followed_by_me = true;
        }
        Ok(ListTeamsResponse::Teams(Json(TeamPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/teams/search", method = "get")]
    async fn search_teams(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(stats): Data<&crate::team_stats::StatsStore>,
        AuthSchema(_jwt_data): AuthSchema,
        #[oai(name = "q")] Query(query): Query<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTeamsResponse> {
        info!("Searching teams with query: {query}");

        let offset = match search_offset(cursor.as_deref()) {
            Ok(o) => o,
            Err(()) => {
                return Ok(ListTeamsResponse::Teams(Json(TeamPage {
                    items: vec![],
                    next_cursor: None,
                })));
            }
        };
        let limit = page_limit(limit);
        let os = crate::team_stats::store(stats);
        let (ids, total) =
            agon_services_core::opensearch::search_teams(os, Some(&query), offset, limit)
                .await
                .map_err(opensearch_internal)?;
        let consumed = offset.saturating_add(ids.len() as u32);
        let next_offset = (u64::from(consumed) < total && !ids.is_empty()).then_some(consumed);

        let teams = batch_team_metas(dao, &ids).await?;
        let items = ordered_team_items(&ids, &teams);
        Ok(ListTeamsResponse::Teams(Json(TeamPage {
            items,
            next_cursor: search_cursor(next_offset),
        })))
    }

    #[oai(path = "/teams", method = "post")]
    async fn create_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateTeamInput>,
    ) -> Result<CreateTeamResponse> {
        info!("Creating team {}", input.name);
        let input = input.0;
        let uid = require_uid(dao, &jwt_data).await?;

        // Resolve the attached asset (must be Uploaded, owned by the caller, and
        // of `team_logo` purpose) to its stored URL — same check `PATCH
        // /users/me` runs for a profile picture.
        let logo_url = match &input.logo_asset_id {
            Some(asset_id) => {
                let ids = std::slice::from_ref(asset_id);
                match resolve_asset_urls(dao, &uid, "team_logo", ids).await? {
                    Ok(resolved) => resolved.into_iter().next().map(|(_, url)| url),
                    Err(msg) => {
                        return Ok(CreateTeamResponse::ValidationError(PlainText(msg)));
                    }
                }
            }
            None => None,
        };

        let sports = match team_sport_tags(input.sports.as_deref().unwrap_or_default()) {
            Ok(tags) => tags,
            Err(msg) => return Ok(CreateTeamResponse::ValidationError(PlainText(msg))),
        };

        let now = now_iso();
        let team = dao::records::TeamRecord {
            id: new_id(),
            name: input.name,
            logo_url,
            invite_token: Some(new_id()),
            follower_count: 0,
            created_at: now.clone(),
            colour: None,
            tournament_id: None,
            sports,
            members_join_default: input.members_join_default.unwrap_or(false),
        };
        // The creator becomes the first member with the Owner role (already
        // an Agon user, so no invitation to accept) — permanent, since
        // there's no ownership-transfer flow yet.
        let creator = dao::records::TeamMemberRecord {
            team_id: team.id.clone(),
            membership_id: new_id(),
            user_id: Some(uid.clone()),
            display_name: None,
            role: String::from("owner"),
            invitation: None,
            created_at: now,
        };
        // Creates the team, the creator's membership, and the follow that
        // membership implies (see `Dao::create_team`'s doc comment), all in
        // one transaction.
        match dao.create_team(&team, &creator).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(CreateTeamResponse::ValidationError(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        // Bundle initial invites into creation — each invitee gets a pending
        // roster slot + standalone invitation, exactly like a later `POST
        // /teams/:team_id/invitations` call (see `invite_to_team`). The
        // response is team meta only (see `Team`'s doc comment), so — unlike
        // before members moved to their own paginated endpoint — nothing
        // here needs to re-fetch the roster just to build it.
        if !input.invited_user_ids.is_empty() || !input.invited_external_names.is_empty() {
            let role = input
                .invited_role
                .as_ref()
                .map_or("member", assignable_team_role_str);
            invite_to_team(
                dao,
                &team.id,
                &team.name,
                &uid,
                &input.invited_user_ids,
                &input.invited_external_names,
                role,
            )
            .await?;
        }

        Ok(CreateTeamResponse::Team(Json(team_from_records(
            &team, false,
        ))))
    }

    #[oai(path = "/teams/:team_id", method = "get")]
    async fn get_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
    ) -> Result<GetTeamResponse> {
        info!("Getting team {team_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        match dao.get_team_meta(&team_id).await.map_err(dao_internal)? {
            Some(meta) => {
                let is_followed_by_me = dao
                    .is_following_team(&uid, &team_id)
                    .await
                    .map_err(dao_internal)?;
                Ok(GetTeamResponse::Team(Json(team_from_records(
                    &meta,
                    is_followed_by_me,
                ))))
            }
            None => Ok(GetTeamResponse::NotFound(PlainText(
                "team not found".into(),
            ))),
        }
    }

    /// List a team's members.
    ///
    /// A team's members, paginated (`Dao::list_team_members`, a
    /// `begins_with(SK, "MEMBER#")` range query on the team's own partition).
    /// Split out from `Team` itself (see its doc comment) so a large roster
    /// doesn't grow the team response unboundedly, and so a client can page
    /// through it the same way it already does a user's followers.
    #[oai(path = "/teams/:team_id/members", method = "get")]
    async fn list_team_members(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTeamMembersResponse> {
        info!("Listing members of team {team_id}");
        if dao
            .get_team_meta(&team_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListTeamMembersResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        }
        let page = dao
            .list_team_members(&team_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let items = hydrate_team_members(
            dao,
            page.items.iter().map(team_member_from_record).collect(),
        )
        .await?;
        Ok(ListTeamMembersResponse::Members(Json(TeamMemberPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/teams/:team_id/members", method = "post")]
    async fn add_team_members(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        input: Json<AddTeamMembersInput>,
    ) -> Result<AddTeamMembersResponse> {
        info!("Adding {} members to team {team_id}", input.user_ids.len());
        let uid = require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(AddTeamMembersResponse::Forbidden(PlainText(msg)));
        }

        // Team must exist, and the caller must be its owner or an admin.
        // Keep the meta — adding members doesn't change it, so the same read
        // serves the response too (members are no longer embedded, see
        // `Team`'s doc comment, so there's nothing else to re-fetch).
        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(AddTeamMembersResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_can_manage_team(&agg, &uid) {
            return Ok(AddTeamMembersResponse::Forbidden(PlainText(
                "only the team's owner or an admin can add members".into(),
            )));
        }

        // Add each user as a Member (no invitation — ad-hoc add).
        let now = now_iso();
        for user_id in &input.0.user_ids {
            let member = dao::records::TeamMemberRecord {
                team_id: team_id.clone(),
                membership_id: new_id(),
                user_id: Some(user_id.clone()),
                display_name: None,
                role: String::from("member"),
                invitation: None,
                created_at: now.clone(),
            };
            // Adds the member and the follow that membership implies (see
            // `Dao::add_team_member`'s doc comment) in one transaction.
            dao.add_team_member(&team_id, &member, &now)
                .await
                .map_err(dao_internal)?;
        }

        Ok(AddTeamMembersResponse::Team(Json(team_from_records(
            &agg.team, false,
        ))))
    }

    #[oai(path = "/teams/:team_id", method = "patch")]
    async fn update_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        input: Json<UpdateTeamInput>,
    ) -> Result<UpdateTeamResponse> {
        info!("Updating team {team_id}");
        let input = input.0;
        let uid = require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(UpdateTeamResponse::Forbidden(PlainText(msg)));
        }

        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(UpdateTeamResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_can_manage_team(&agg, &uid) {
            return Ok(UpdateTeamResponse::Forbidden(PlainText(
                "only the team's owner or an admin can update it".into(),
            )));
        }

        // Some(Some(url)) = set a new logo; Some(None) is never produced here
        // (there's no "clear logo" input yet — a fresh asset is the only way
        // to change it); None = leave the logo unchanged.
        let resolved_logo: Option<Option<String>> = match &input.logo_asset_id {
            Some(asset_id) => {
                let ids = std::slice::from_ref(asset_id);
                match resolve_asset_urls(dao, &uid, "team_logo", ids).await? {
                    Ok(resolved) => Some(resolved.into_iter().next().map(|(_, url)| url)),
                    Err(msg) => {
                        return Ok(UpdateTeamResponse::ValidationError(PlainText(msg)));
                    }
                }
            }
            None => None,
        };

        // The given order first, then any sport the team already has that
        // wasn't listed: a team's sports can be reordered, never dropped.
        let sports = match input.sports.as_deref().map(team_sport_tags).transpose() {
            Ok(tags) => tags.map(|given| keep_team_sports(given, &agg.team.sports)),
            Err(msg) => return Ok(UpdateTeamResponse::ValidationError(PlainText(msg))),
        };

        match dao
            .update_team(
                &team_id,
                input.name.as_deref(),
                resolved_logo.as_ref().map(|o| o.as_deref()),
                sports.as_deref(),
                input.members_join_default,
            )
            .await
        {
            Ok(()) => {}
            Err(dao::DaoError::NotFound(_)) => {
                return Ok(UpdateTeamResponse::NotFound(PlainText(
                    "team not found".into(),
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        }
        match dao.get_team_meta(&team_id).await.map_err(dao_internal)? {
            Some(meta) => Ok(UpdateTeamResponse::Team(Json(team_from_records(
                &meta, false,
            )))),
            None => Ok(UpdateTeamResponse::NotFound(PlainText(
                "team not found".into(),
            ))),
        }
    }

    #[oai(path = "/teams/:team_id/members/:member_id", method = "delete")]
    async fn remove_team_member(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        Path(member_id): Path<String>,
    ) -> Result<RemoveTeamMemberResponse> {
        info!("Removing member {member_id} from team {team_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(RemoveTeamMemberResponse::Forbidden(PlainText(msg)));
        }

        // Team must exist, and the caller must be its owner or an admin.
        // Keep the aggregate — removing a member doesn't change the meta, so
        // `agg.team` serves the response too.
        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(RemoveTeamMemberResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_can_manage_team(&agg, &uid) {
            return Ok(RemoveTeamMemberResponse::Forbidden(PlainText(
                "only the team's owner or an admin can remove members".into(),
            )));
        }
        // The owner can never be removed via this endpoint — an admin
        // kicking the owner (or the owner kicking themselves) would leave
        // the team permanently adminless-of-owners, since there's no
        // ownership-transfer flow to recover with. Deleting the whole team
        // is the owner's only way out.
        if agg
            .members
            .iter()
            .any(|m| m.membership_id == member_id && m.role == "owner")
        {
            return Ok(RemoveTeamMemberResponse::Forbidden(PlainText(
                "the team's owner can't be removed".into(),
            )));
        }

        match dao.remove_team_member(&team_id, &member_id).await {
            Ok(()) => {}
            Err(dao::DaoError::NotFound(_)) => {
                return Ok(RemoveTeamMemberResponse::NotFound(PlainText(
                    "member not found".into(),
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        }
        Ok(RemoveTeamMemberResponse::Team(Json(team_from_records(
            &agg.team, false,
        ))))
    }

    /// Change a team member's role.
    ///
    /// Change a member's role between `admin` and `member` — never `owner`,
    /// which is permanent (see `AssignableTeamRole`'s doc comment). Owner or
    /// admin may call this; the target can't be the team's owner (their role
    /// can't be changed by anyone, including themselves).
    #[oai(path = "/teams/:team_id/members/:member_id", method = "patch")]
    async fn update_team_member_role(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        Path(member_id): Path<String>,
        input: Json<UpdateTeamMemberRoleInput>,
    ) -> Result<UpdateTeamMemberRoleResponse> {
        info!("Setting role of member {member_id} on team {team_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(UpdateTeamMemberRoleResponse::Forbidden(PlainText(msg)));
        }

        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(UpdateTeamMemberRoleResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_can_manage_team(&agg, &uid) {
            return Ok(UpdateTeamMemberRoleResponse::Forbidden(PlainText(
                "only the team's owner or an admin can change a member's role".into(),
            )));
        }
        let Some(target) = agg.members.iter().find(|m| m.membership_id == member_id) else {
            return Ok(UpdateTeamMemberRoleResponse::NotFound(PlainText(
                "member not found".into(),
            )));
        };
        if target.role == "owner" {
            return Ok(UpdateTeamMemberRoleResponse::Forbidden(PlainText(
                "the team's owner's role can't be changed".into(),
            )));
        }

        dao.update_team_member_role(&team_id, &member_id, assignable_team_role_str(&input.role))
            .await
            .map_err(dao_internal)?;
        Ok(UpdateTeamMemberRoleResponse::Ok)
    }

    /// Delete a team.
    ///
    /// Permanently delete a team — owner-only. Cascades: every membership and
    /// follow edge in the team's partition is deleted along with it
    /// (`Dao::delete_team`), not just the team's own meta item.
    #[oai(path = "/teams/:team_id", method = "delete")]
    async fn delete_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
    ) -> Result<DeleteTeamResponse> {
        info!("Deleting team {team_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(DeleteTeamResponse::Forbidden(PlainText(msg)));
        }

        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(DeleteTeamResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_is_team_owner(&agg, &uid) {
            return Ok(DeleteTeamResponse::Forbidden(PlainText(
                "only the team's owner can delete it".into(),
            )));
        }

        dao.delete_team(&team_id).await.map_err(dao_internal)?;
        Ok(DeleteTeamResponse::Ok)
    }

    /// Leave a team.
    ///
    /// Leave a team the caller is an accepted member of. The owner can't
    /// leave this way — `POST /teams/:team_id/transfer-ownership` first,
    /// which hands the role to someone else and demotes the caller to admin,
    /// at which point this works. Without that block a leaving owner would
    /// take the role with them, leaving the team permanently ownerless (no
    /// transfer flow to recover with once nobody holds it).
    #[oai(path = "/teams/:team_id/leave", method = "post")]
    async fn leave_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
    ) -> Result<LeaveTeamResponse> {
        info!("Leaving team {team_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(LeaveTeamResponse::ValidationError(PlainText(msg)));
        }

        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(LeaveTeamResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        let Some(membership) = caller_team_membership(&agg, &uid) else {
            return Ok(LeaveTeamResponse::NotFound(PlainText(
                "you're not a member of this team".into(),
            )));
        };
        if membership.role == "owner" {
            return Ok(LeaveTeamResponse::ValidationError(PlainText(
                "transfer ownership to someone else before leaving".into(),
            )));
        }

        dao.remove_team_member(&team_id, &membership.membership_id)
            .await
            .map_err(dao_internal)?;
        Ok(LeaveTeamResponse::Ok)
    }

    /// Transfer team ownership.
    ///
    /// Hand the `owner` role to another accepted member; the caller (the
    /// current owner) becomes an admin. Owner-only — including the fact that
    /// there's no other way to become the target of this: an admin can't
    /// promote themselves to owner via `PATCH .../members/:member_id` either
    /// (`AssignableTeamRole` excludes `Owner` entirely), so this endpoint is
    /// the only path ownership ever moves through.
    #[oai(path = "/teams/:team_id/transfer-ownership", method = "post")]
    async fn transfer_team_ownership(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        input: Json<TransferTeamOwnershipInput>,
    ) -> Result<TransferTeamOwnershipResponse> {
        info!("Transferring ownership of team {team_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(TransferTeamOwnershipResponse::Forbidden(PlainText(msg)));
        }

        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(TransferTeamOwnershipResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_is_team_owner(&agg, &uid) {
            return Ok(TransferTeamOwnershipResponse::Forbidden(PlainText(
                "only the team's owner can transfer ownership".into(),
            )));
        }
        // Always `Some` here — `caller_is_team_owner` already confirmed it.
        let from = caller_team_membership(&agg, &uid).expect("caller is the owner, just checked");
        let Some(to) = agg
            .members
            .iter()
            .find(|m| m.membership_id == input.member_id)
        else {
            return Ok(TransferTeamOwnershipResponse::NotFound(PlainText(
                "member not found".into(),
            )));
        };
        if to.membership_id == from.membership_id {
            return Ok(TransferTeamOwnershipResponse::ValidationError(PlainText(
                "already the owner".into(),
            )));
        }
        let to_is_accepted = to.user_id.is_some()
            && to
                .invitation
                .as_ref()
                .is_none_or(|inv| inv.status == "accepted");
        if !to_is_accepted {
            return Ok(TransferTeamOwnershipResponse::ValidationError(PlainText(
                "ownership can only go to an accepted member".into(),
            )));
        }

        dao.transfer_team_ownership(&team_id, &from.membership_id, &to.membership_id)
            .await
            .map_err(dao_internal)?;
        Ok(TransferTeamOwnershipResponse::Ok)
    }
}

/// Validate a team's sport list (`CreateTeamInput.sports` /
/// `UpdateTeamInput.sports`) into stored sport tags, order kept. The enum
/// already restricts each entry to a known sport; this refuses duplicates,
/// since the list is an ordering (first = default) and a repeat makes that
/// ambiguous.
fn team_sport_tags(sports: &[MatchType]) -> std::result::Result<Vec<String>, String> {
    let mut tags: Vec<String> = Vec::with_capacity(sports.len());
    for sport in sports {
        let tag = match_type_tag(sport);
        if tags.iter().any(|t| t == tag) {
            return Err(format!("sport `{tag}` is listed more than once"));
        }
        tags.push(tag.to_string());
    }
    Ok(tags)
}

/// A team's sport list after an edit: `given` in its order (its first is
/// the new default), then every sport in `existing` that `given` left out,
/// in their old order. Sports are added automatically as a team plays them,
/// so an edit can reorder or add, never drop.
fn keep_team_sports(given: Vec<String>, existing: &[String]) -> Vec<String> {
    let mut out = given;
    for tag in existing {
        if !out.contains(tag) {
            out.push(tag.clone());
        }
    }
    out
}

#[cfg(test)]
mod team_settings_tests {
    use super::*;

    #[test]
    fn team_sports_keep_order_and_refuse_repeats() {
        assert_eq!(
            team_sport_tags(&[MatchType::Cricket, MatchType::Football]).unwrap(),
            vec!["cricket".to_string(), "football".to_string()]
        );
        assert!(team_sport_tags(&[]).unwrap().is_empty());
        assert!(team_sport_tags(&[MatchType::Football, MatchType::Football]).is_err());
    }

    #[test]
    fn team_sport_edits_reorder_but_never_drop() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // New default first, the rest kept in their old order.
        assert_eq!(
            keep_team_sports(s(&["netball"]), &s(&["football", "netball", "cricket"])),
            s(&["netball", "football", "cricket"])
        );
        // An empty edit changes nothing.
        assert_eq!(
            keep_team_sports(Vec::new(), &s(&["football", "cricket"])),
            s(&["football", "cricket"])
        );
        // Adding a sport the team hasn't played yet.
        assert_eq!(
            keep_team_sports(s(&["football", "tennis"]), &s(&["football"])),
            s(&["football", "tennis"])
        );
    }
}
