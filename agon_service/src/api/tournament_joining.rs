//! Players entering a tournament themselves: the open-join policy, join links,
//! joining, asking to join (and an admin approving), and leaving. The same
//! ways in as a match has, for a players tournament while it's still open.

use crate::access::{AuthSchema, require_uid};
use crate::mapping;
use crate::mapping::{
    dao_internal, matches_played_for_sport, tournament_entry_from_record, tournament_from_record,
    tournament_join_link_from_record,
};
use crate::membership::{OpenJoinAudience, OpenJoinPolicyInput};
use crate::models::{
    JoinTournamentInput, Tournament, TournamentEntry, TournamentJoinLink, TournamentJoinLinkPreview,
};
use crate::permissions::caller_is_tournament_admin;
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use agon_services_core::dao::records::{
    EligibilityRuleRecord, InvitationContextRecord, JoinSourceRecord, OpenJoinPolicyRecord,
    TournamentEntryAudienceRecord, TournamentEntryRecord, TournamentRecord,
};
use poem::Result;
use poem::web::Data;
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

/// Validate a tournament's open-join policy input and build its record.
/// `None` in is `None` out: a private tournament. Only a players tournament
/// can be open, to individuals; `max_open_spots` is dropped because
/// `max_teams` already caps entries. `Err` carries a user-facing message.
pub(super) fn tournament_open_join_to_record(
    audience: TournamentEntryAudienceRecord,
    input: Option<&OpenJoinPolicyInput>,
) -> std::result::Result<Option<OpenJoinPolicyRecord>, String> {
    let Some(input) = input else {
        return Ok(None);
    };
    if audience != TournamentEntryAudienceRecord::Players {
        return Err(
            "only a players tournament can be opened to join; add or invite teams instead".into(),
        );
    }
    if input.audience != OpenJoinAudience::Individuals {
        return Err("a players tournament can only be opened to individuals".into());
    }
    let mut record = mapping::open_join_policy_to_record(input);
    record.max_open_spots = None;
    Ok(Some(record))
}

/// Whether `uid` meets every eligibility rule of a tournament's open-join
/// policy. `Some(reason)` when they don't. A minimum rating has no ladder to
/// read from on a tournament, so it never applies here (and the API can't
/// set one).
async fn caller_meets_tournament_rules(
    dao: &dao::Dao,
    rules: &[EligibilityRuleRecord],
    tournament: &TournamentRecord,
    uid: &str,
) -> Result<Option<String>> {
    for rule in rules {
        match rule {
            EligibilityRuleRecord::MinRating { .. } => {}
            EligibilityRuleRecord::MinMatchesPlayed { min } => {
                let played = dao
                    .get_user(uid)
                    .await
                    .map_err(dao_internal)?
                    .map(|u| matches_played_for_sport(&u.stats, &tournament.match_type))
                    .unwrap_or(0);
                if played < *min as u64 {
                    return Ok(Some(format!(
                        "this tournament needs at least {min} matches played in this sport to join"
                    )));
                }
            }
        }
    }
    Ok(None)
}

/// Why a tournament can't take players joining themselves right now, if it
/// can't: a teams tournament, or one that has already started.
fn joinable_refusal(tournament: &TournamentRecord) -> Option<String> {
    if tournament.entry_audience != TournamentEntryAudienceRecord::Players {
        return Some("players can't join a teams tournament themselves".into());
    }
    if tournament.status != "open" {
        return Some("this tournament has started, so only an admin can add players now".into());
    }
    None
}

fn is_full(tournament: &TournamentRecord) -> bool {
    tournament
        .max_teams
        .is_some_and(|max| tournament.entry_count >= max as u64)
}

#[derive(ApiResponse)]
enum SetTournamentOpenJoinResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum CreateTournamentJoinLinkResponse {
    #[oai(status = 200)]
    JoinLink(Json<TournamentJoinLink>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListTournamentJoinLinksResponse {
    #[oai(status = 200)]
    JoinLinks(Json<Vec<TournamentJoinLink>>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum RevokeTournamentJoinLinkResponse {
    #[oai(status = 204)]
    Ok,

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetTournamentJoinLinkPreviewResponse {
    #[oai(status = 200)]
    Preview(Json<TournamentJoinLinkPreview>),

    /// No such link, or it's been revoked.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum JoinTournamentResponse {
    /// The caller's entry: `"accepted"`, or `"requested"` when the
    /// tournament asks players to request to join first.
    #[oai(status = 200)]
    Entry(Json<TournamentEntry>),

    /// The tournament isn't taking players this way: it's private, a teams
    /// tournament, already started, or the caller doesn't meet its rules.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller already has an entry (or a request), or the tournament is
    /// full.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

#[derive(ApiResponse)]
enum LeaveTournamentResponse {
    /// The caller's entry (or request) is gone.
    #[oai(status = 204)]
    Ok,

    /// The tournament has started.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The tournament doesn't exist, or the caller has no entry in it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The entry changed while leaving; try again.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

#[derive(ApiResponse)]
enum ApproveTournamentEntryResponse {
    #[oai(status = 200)]
    Entry(Json<TournamentEntry>),

    /// The tournament has started.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// No such tournament, or no request from this entrant.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The tournament is full.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

pub(super) struct TournamentJoiningApi;

#[OpenApi]
impl TournamentJoiningApi {
    /// Open a players tournament to anyone who meets its rules.
    ///
    /// Admin only. Replaces any existing policy. `audience` must be
    /// `individuals`; `requires_approval` makes players ask to join, and an
    /// admin approves each request (`POST
    /// /tournaments/:id/entries/:entrant_id/approve`).
    #[oai(
        path = "/tournaments/:tournament_id/open-join",
        method = "put",
        operation_id = "set_tournament_open_join"
    )]
    async fn set_tournament_open_join(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        input: Json<OpenJoinPolicyInput>,
    ) -> Result<SetTournamentOpenJoinResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(mut tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(SetTournamentOpenJoinResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(SetTournamentOpenJoinResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can change who can join".into(),
            )));
        }
        let record = match tournament_open_join_to_record(tournament.entry_audience, Some(&input.0))
        {
            Ok(r) => r,
            Err(msg) => {
                return Ok(SetTournamentOpenJoinResponse::ValidationError(PlainText(
                    msg,
                )));
            }
        };
        dao.set_tournament_open_join(&tournament_id, record.as_ref())
            .await
            .map_err(dao_internal)?;
        tournament.open_join = record;
        Ok(SetTournamentOpenJoinResponse::Tournament(Json(
            tournament_from_record(&tournament),
        )))
    }

    /// Make a tournament private again.
    ///
    /// Admin only. Idempotent. Entries already in stay; only new self-joins
    /// stop. Join links keep working until revoked.
    #[oai(
        path = "/tournaments/:tournament_id/open-join",
        method = "delete",
        operation_id = "clear_tournament_open_join"
    )]
    async fn clear_tournament_open_join(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<SetTournamentOpenJoinResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(mut tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(SetTournamentOpenJoinResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(SetTournamentOpenJoinResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can change who can join".into(),
            )));
        }
        dao.set_tournament_open_join(&tournament_id, None)
            .await
            .map_err(dao_internal)?;
        tournament.open_join = None;
        Ok(SetTournamentOpenJoinResponse::Tournament(Json(
            tournament_from_record(&tournament),
        )))
    }

    /// Create a tournament join link.
    ///
    /// Admin only, players tournaments only. A many-use link: anyone who
    /// opens it can join while the tournament is open, up to `max_teams`.
    /// Returns the existing active link if there is one.
    #[oai(
        path = "/tournaments/:tournament_id/join-links",
        method = "post",
        operation_id = "create_tournament_join_link"
    )]
    async fn create_tournament_join_link(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<CreateTournamentJoinLinkResponse> {
        info!("Creating join link for tournament {tournament_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(CreateTournamentJoinLinkResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(CreateTournamentJoinLinkResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can create a join link".into(),
            )));
        }
        if let Some(reason) = joinable_refusal(&tournament) {
            return Ok(CreateTournamentJoinLinkResponse::ValidationError(
                PlainText(reason),
            ));
        }
        // One link is enough: hand back the active one if there is one.
        let existing = dao
            .list_tournament_join_links(&tournament_id, None, 100)
            .await
            .map_err(dao_internal)?;
        if let Some(found) = existing.items.iter().find(|l| l.revoked_at.is_none()) {
            return Ok(CreateTournamentJoinLinkResponse::JoinLink(Json(
                tournament_join_link_from_record(found),
            )));
        }
        let link = dao::records::JoinLinkRecord {
            id: new_id(),
            token: new_id(),
            context: InvitationContextRecord::Tournament {
                tournament_id: tournament_id.clone(),
                tournament_name: tournament.name.clone(),
            },
            scope: Default::default(),
            created_by_user_id: uid,
            created_at: now_iso(),
            revoked_at: None,
        };
        dao.create_join_link(&link).await.map_err(dao_internal)?;
        Ok(CreateTournamentJoinLinkResponse::JoinLink(Json(
            tournament_join_link_from_record(&link),
        )))
    }

    /// List a tournament's join links, newest first. Admin only.
    #[oai(
        path = "/tournaments/:tournament_id/join-links",
        method = "get",
        operation_id = "list_tournament_join_links"
    )]
    async fn list_tournament_join_links(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<ListTournamentJoinLinksResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(ListTournamentJoinLinksResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(ListTournamentJoinLinksResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can list its join links".into(),
            )));
        }
        // A tournament has a handful of links at most, so one page is enough.
        let page = dao
            .list_tournament_join_links(&tournament_id, None, 100)
            .await
            .map_err(dao_internal)?;
        Ok(ListTournamentJoinLinksResponse::JoinLinks(Json(
            page.items
                .iter()
                .map(tournament_join_link_from_record)
                .collect(),
        )))
    }

    /// Revoke a tournament join link. Players who joined through it stay in.
    #[oai(
        path = "/tournaments/:tournament_id/join-links/:join_link_id",
        method = "delete",
        operation_id = "revoke_tournament_join_link"
    )]
    async fn revoke_tournament_join_link(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        Path(join_link_id): Path<String>,
    ) -> Result<RevokeTournamentJoinLinkResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(RevokeTournamentJoinLinkResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(RevokeTournamentJoinLinkResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can revoke its join links".into(),
            )));
        }
        let belongs = dao
            .get_join_link(&join_link_id)
            .await
            .map_err(dao_internal)?
            .is_some_and(|link| {
                matches!(&link.context, InvitationContextRecord::Tournament { tournament_id: t, .. } if t == &tournament_id)
            });
        if !belongs {
            return Ok(RevokeTournamentJoinLinkResponse::NotFound(PlainText(
                "join link not found".into(),
            )));
        }
        match dao.revoke_join_link(&join_link_id, &now_iso()).await {
            Ok(()) => Ok(RevokeTournamentJoinLinkResponse::Ok),
            Err(dao::DaoError::NotFound(_)) => Ok(RevokeTournamentJoinLinkResponse::NotFound(
                PlainText("join link not found".into()),
            )),
            Err(e) => Err(dao_internal(e)),
        }
    }

    /// Preview a tournament join link by token.
    ///
    /// Public and unauthenticated, like `GET /join-links/by-token/:token`: a
    /// link has to be previewable before the holder has signed in.
    #[oai(
        path = "/tournament-join-links/by-token/:token",
        method = "get",
        operation_id = "get_tournament_join_link_preview"
    )]
    async fn get_tournament_join_link_preview(
        &self,
        Data(dao): Data<&dao::Dao>,
        Path(token): Path<String>,
    ) -> Result<GetTournamentJoinLinkPreviewResponse> {
        let not_found = || {
            Ok(GetTournamentJoinLinkPreviewResponse::NotFound(PlainText(
                "no join link matches that token".into(),
            )))
        };
        let Some(link) = dao
            .get_join_link_by_token(&token)
            .await
            .map_err(dao_internal)?
            .filter(|l| l.revoked_at.is_none())
        else {
            return not_found();
        };
        let InvitationContextRecord::Tournament { tournament_id, .. } = &link.context else {
            return not_found();
        };
        let Some(tournament) = dao
            .get_tournament(tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return not_found();
        };
        Ok(GetTournamentJoinLinkPreviewResponse::Preview(Json(
            TournamentJoinLinkPreview {
                tournament_id: tournament.id.clone(),
                tournament_name: tournament.name.clone(),
                match_type: mapping::match_type_from_tag(&tournament.match_type),
                format: mapping::tournament_format_from_record(tournament.format),
                status: tournament.status.clone(),
                first_round_starts_at: mapping::parse_ts(&tournament.first_round_starts_at),
                location: tournament
                    .location
                    .as_ref()
                    .map(mapping::location_from_record),
                entry_count: tournament.entry_count,
                max_teams: tournament.max_teams,
            },
        )))
    }

    /// Join a players tournament.
    ///
    /// With a join link's `token`, the caller is in straight away. Without
    /// one, the tournament's open-join policy decides: the caller must meet
    /// its rules, and if it requires approval they get a `"requested"`
    /// entry for an admin to approve. Only while the tournament is open:
    /// once it starts, only an admin can add players.
    #[oai(
        path = "/tournaments/:tournament_id/join",
        method = "post",
        operation_id = "join_tournament"
    )]
    async fn join_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        input: Json<JoinTournamentInput>,
    ) -> Result<JoinTournamentResponse> {
        info!("Joining tournament {tournament_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(JoinTournamentResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if let Some(reason) = joinable_refusal(&tournament) {
            return Ok(JoinTournamentResponse::ValidationError(PlainText(reason)));
        }
        if let Some(existing) = dao
            .get_tournament_entry(&tournament_id, &uid)
            .await
            .map_err(dao_internal)?
        {
            let msg = if existing.status == "requested" {
                "you've already asked to join this tournament"
            } else {
                "you're already in this tournament"
            };
            return Ok(JoinTournamentResponse::Conflict(PlainText(msg.into())));
        }

        let (status, joined_via) = match &input.token {
            Some(token) => {
                let link = dao
                    .get_join_link_by_token(token)
                    .await
                    .map_err(dao_internal)?
                    .filter(|l| l.revoked_at.is_none())
                    .filter(|l| {
                        matches!(&l.context, InvitationContextRecord::Tournament { tournament_id: t, .. } if t == &tournament_id)
                    });
                let Some(link) = link else {
                    return Ok(JoinTournamentResponse::NotFound(PlainText(
                        "join link not found".into(),
                    )));
                };
                ("accepted", JoinSourceRecord::Link { link_id: link.id })
            }
            None => {
                let Some(policy) = &tournament.open_join else {
                    return Ok(JoinTournamentResponse::ValidationError(PlainText(
                        "this tournament is private: ask an admin for a join link".into(),
                    )));
                };
                if let Some(reason) =
                    caller_meets_tournament_rules(dao, &policy.rules, &tournament, &uid).await?
                {
                    return Ok(JoinTournamentResponse::ValidationError(PlainText(reason)));
                }
                let status = if policy.requires_approval {
                    "requested"
                } else {
                    "accepted"
                };
                (status, JoinSourceRecord::Open)
            }
        };
        if status == "accepted" && is_full(&tournament) {
            return Ok(JoinTournamentResponse::Conflict(PlainText(
                "this tournament is full".into(),
            )));
        }

        let entry = TournamentEntryRecord {
            tournament_id: tournament_id.clone(),
            entrant_id: uid.clone(),
            status: status.to_string(),
            seed: None,
            squad: None,
            display_name: None,
            added_by_user_id: uid,
            joined_via: Some(joined_via),
            created_at: now_iso(),
        };
        match dao.create_tournament_entry(&entry).await {
            Ok(()) => Ok(JoinTournamentResponse::Entry(Json(
                tournament_entry_from_record(&entry),
            ))),
            Err(dao::DaoError::Conflict(msg)) => {
                Ok(JoinTournamentResponse::Conflict(PlainText(msg)))
            }
            Err(e) => Err(dao_internal(e)),
        }
    }

    /// Leave a tournament, or withdraw a request to join. Only while it's
    /// open: once started, an admin has to take the player out.
    #[oai(
        path = "/tournaments/:tournament_id/leave",
        method = "post",
        operation_id = "leave_tournament"
    )]
    async fn leave_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<LeaveTournamentResponse> {
        info!("Leaving tournament {tournament_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(LeaveTournamentResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        let Some(entry) = dao
            .get_tournament_entry(&tournament_id, &uid)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(LeaveTournamentResponse::NotFound(PlainText(
                "you're not in this tournament".into(),
            )));
        };
        if tournament.status != "open" {
            return Ok(LeaveTournamentResponse::ValidationError(PlainText(
                "this tournament has started; ask an admin to take you out".into(),
            )));
        }
        match dao.delete_tournament_entry(&entry).await {
            Ok(()) => Ok(LeaveTournamentResponse::Ok),
            Err(dao::DaoError::Conflict(msg)) => {
                Ok(LeaveTournamentResponse::Conflict(PlainText(msg)))
            }
            Err(e) => Err(dao_internal(e)),
        }
    }

    /// Approve a request to join. Admin only, while the tournament is open.
    /// Decline a request by withdrawing the entry (`DELETE
    /// /tournaments/:id/entries/:entrant_id`).
    #[oai(
        path = "/tournaments/:tournament_id/entries/:entrant_id/approve",
        method = "post",
        operation_id = "approve_tournament_entry"
    )]
    async fn approve_tournament_entry(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        Path(entrant_id): Path<String>,
    ) -> Result<ApproveTournamentEntryResponse> {
        info!("Approving {entrant_id}'s request to join tournament {tournament_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(ApproveTournamentEntryResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(ApproveTournamentEntryResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can approve requests".into(),
            )));
        }
        if tournament.status != "open" {
            return Ok(ApproveTournamentEntryResponse::ValidationError(PlainText(
                format!("tournament is `{}`, not `open`", tournament.status),
            )));
        }
        let Some(mut entry) = dao
            .get_tournament_entry(&tournament_id, &entrant_id)
            .await
            .map_err(dao_internal)?
            .filter(|e| e.status == "requested")
        else {
            return Ok(ApproveTournamentEntryResponse::NotFound(PlainText(
                "no request to join from this player".into(),
            )));
        };
        if is_full(&tournament) {
            return Ok(ApproveTournamentEntryResponse::Conflict(PlainText(
                "this tournament is full".into(),
            )));
        }
        match dao
            .approve_tournament_entry(&tournament_id, &entrant_id)
            .await
        {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(ApproveTournamentEntryResponse::Conflict(PlainText(msg)));
            }
            Err(dao::DaoError::NotFound(_)) => {
                return Ok(ApproveTournamentEntryResponse::NotFound(PlainText(
                    "no request to join from this player".into(),
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        }
        entry.status = "accepted".to_string();
        Ok(ApproveTournamentEntryResponse::Entry(Json(
            tournament_entry_from_record(&entry),
        )))
    }
}
