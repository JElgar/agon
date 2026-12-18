use crate::access::{AuthSchema, require_uid};
use crate::mapping;
use crate::mapping::{dao_internal, tournament_entry_from_record};
use crate::models::{
    AddTournamentEntryInput, AssignTournamentEntrySquadInput, SetSquadLabelInput, Tournament,
    TournamentEntry, TournamentEntryPage,
};
use crate::pagination::page_limit;
use crate::permissions::{caller_can_manage_team, caller_is_tournament_admin};
use crate::util::now_iso;
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

#[derive(ApiResponse)]
enum ListTournamentEntriesResponse {
    #[oai(status = 200)]
    Entries(Json<TournamentEntryPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum AddTournamentEntryResponse {
    #[oai(status = 200)]
    Entry(Json<TournamentEntry>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The tournament (or, for `"teams"`, the entrant team) doesn't exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// This entrant already has an entry.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

#[derive(ApiResponse)]
enum AssignTournamentEntrySquadResponse {
    #[oai(status = 200)]
    Entry(Json<TournamentEntry>),

    /// The tournament isn't teamless, or isn't `"open"`.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum SetSquadLabelResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    /// The tournament isn't teamless, or isn't `"open"`.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum WithdrawTournamentEntryResponse {
    /// The entry no longer exists.
    #[oai(status = 204)]
    Ok,

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

pub(super) struct TournamentEntriesApi;

#[OpenApi]
impl TournamentEntriesApi {
    /// List a tournament's entries, paginated. Read-only, no authority check.
    #[oai(path = "/tournaments/:tournament_id/entries", method = "get")]
    async fn list_tournament_entries(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`. Omit for the first page.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTournamentEntriesResponse> {
        info!("Listing entries of tournament {tournament_id}");
        require_uid(dao, &jwt_data).await?;
        if dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListTournamentEntriesResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        }
        let page = dao
            .list_tournament_entries(&tournament_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        Ok(ListTournamentEntriesResponse::Entries(Json(
            TournamentEntryPage {
                items: page
                    .items
                    .iter()
                    .map(tournament_entry_from_record)
                    .collect(),
                next_cursor: page.next_cursor,
            },
        )))
    }

    /// An admin adds an entrant directly: a team, a player, or (players
    /// tournaments) a guest by name. Only while the tournament is still
    /// `"open"`, or for a rotating tournament's pool, while it runs. Only a
    /// team the caller owns or admins: invite any other team with
    /// `POST /tournaments/{id}/teams`.
    #[oai(path = "/tournaments/:tournament_id/entries", method = "post")]
    async fn add_tournament_entry(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        input: Json<AddTournamentEntryInput>,
    ) -> Result<AddTournamentEntryResponse> {
        info!(
            "Adding entry {} to tournament {tournament_id}",
            input.entrant_id
        );
        let input = input.0;
        let uid = require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(AddTournamentEntryResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(AddTournamentEntryResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can add entries".into(),
            )));
        }
        let rotating = tournament.format == dao::records::TournamentFormatRecord::Rotating;
        // A rotating tournament keeps taking players once it's running: the
        // entries are the pool each round draws from.
        let accepts_entries =
            tournament.status == "open" || (rotating && tournament.status == "in_progress");
        if !accepts_entries {
            return Ok(AddTournamentEntryResponse::ValidationError(PlainText(
                format!("tournament is `{}`, not `open`", tournament.status),
            )));
        }
        let guest_name = input
            .guest_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string);
        let players =
            tournament.entry_audience == dao::records::TournamentEntryAudienceRecord::Players;
        if input.guest_name.is_some() && (!players || guest_name.is_none()) {
            return Ok(AddTournamentEntryResponse::ValidationError(PlainText(
                "guests can only be added, with a name, to a players tournament".into(),
            )));
        }
        let entrant_id = match &guest_name {
            Some(_) => crate::util::new_id(),
            None if input.entrant_id.is_empty() => {
                return Ok(AddTournamentEntryResponse::ValidationError(PlainText(
                    "entrant_id is required".into(),
                )));
            }
            None => input.entrant_id.clone(),
        };
        if tournament.seeding == dao::records::TournamentSeedingRecord::Manual
            && input.seed.is_none()
        {
            return Ok(AddTournamentEntryResponse::ValidationError(PlainText(
                "this tournament uses manual seeding — seed is required".into(),
            )));
        }
        if let Some(max) = tournament.max_teams
            && tournament.entry_count >= max as u64
        {
            return Ok(AddTournamentEntryResponse::ValidationError(PlainText(
                format!("tournament is already full ({max} entries)"),
            )));
        }
        if tournament.entry_audience == dao::records::TournamentEntryAudienceRecord::Teams {
            let Some(team) = dao
                .get_team(&input.entrant_id)
                .await
                .map_err(dao_internal)?
            else {
                return Ok(AddTournamentEntryResponse::NotFound(PlainText(
                    "team not found".into(),
                )));
            };
            // A squad's team only plays in the tournament that made it.
            if team.team.is_tournament_team() {
                return Ok(AddTournamentEntryResponse::ValidationError(PlainText(
                    "a tournament squad's team can't enter another tournament".into(),
                )));
            }
            if !caller_can_manage_team(&team, &uid) {
                return Ok(AddTournamentEntryResponse::Forbidden(PlainText(
                    "you don't own or admin that team: invite it with POST /tournaments/{id}/teams"
                        .into(),
                )));
            }
        }

        let entry = dao::records::TournamentEntryRecord {
            tournament_id: tournament_id.clone(),
            entrant_id,
            status: "accepted".to_string(),
            seed: input.seed,
            // Unassigned until the organiser calls the squad endpoint below
            // — only meaningful on a teamless tournament.
            squad: None,
            display_name: guest_name,
            added_by_user_id: uid,
            joined_via: None,
            created_at: now_iso(),
        };
        match dao.create_tournament_entry(&entry).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(AddTournamentEntryResponse::Conflict(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        Ok(AddTournamentEntryResponse::Entry(Json(
            tournament_entry_from_record(&entry),
        )))
    }

    /// Assign (or reassign) which fixed squad a teamless entrant plays in —
    /// same shape as assigning an unassigned player to a side in an
    /// ordinary match. Organiser-only, and only while the tournament is
    /// still `"open"`; `start` requires every accepted entry to have one.
    #[oai(
        path = "/tournaments/:tournament_id/entries/:entrant_id/squad",
        method = "post"
    )]
    async fn assign_tournament_entry_squad(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        Path(entrant_id): Path<String>,
        input: Json<AssignTournamentEntrySquadInput>,
    ) -> Result<AssignTournamentEntrySquadResponse> {
        info!(
            "Assigning entry {entrant_id} in tournament {tournament_id} to squad {}",
            input.squad
        );
        let uid = require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(AssignTournamentEntrySquadResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(AssignTournamentEntrySquadResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can assign squads".into(),
            )));
        }
        if tournament.entry_audience != dao::records::TournamentEntryAudienceRecord::Players {
            return Ok(AssignTournamentEntrySquadResponse::ValidationError(
                PlainText("squads only apply to a teamless tournament".into()),
            ));
        }
        if tournament.format == dao::records::TournamentFormatRecord::Rotating {
            return Ok(AssignTournamentEntrySquadResponse::ValidationError(
                PlainText("a rotating tournament has no squads".into()),
            ));
        }
        if tournament.status != "open" {
            return Ok(AssignTournamentEntrySquadResponse::ValidationError(
                PlainText(format!("tournament is `{}`, not `open`", tournament.status)),
            ));
        }
        let Some(mut entry) = dao
            .get_tournament_entry(&tournament_id, &entrant_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(AssignTournamentEntrySquadResponse::NotFound(PlainText(
                "entry not found".into(),
            )));
        };
        dao.set_tournament_entry_squad(&tournament_id, &entrant_id, input.squad)
            .await
            .map_err(dao_internal)?;
        entry.squad = Some(input.squad);
        Ok(AssignTournamentEntrySquadResponse::Entry(Json(
            tournament_entry_from_record(&entry),
        )))
    }

    /// Set (or replace) a squad's name/colour, same idea as naming/colouring
    /// an ad-hoc match side — purely organisational, no existence check on
    /// the squad itself (a squad is just an index an entry's `squad` field
    /// points at). While the tournament is `"open"` it only sets the label,
    /// which `start` requires for every squad and copies onto the squad's
    /// tournament team. While it's `"in_progress"` it also renames that team,
    /// so every match shows the new name and colour.
    #[oai(path = "/tournaments/:tournament_id/squads/:squad", method = "put")]
    async fn set_tournament_squad_label(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        Path(squad): Path<u32>,
        input: Json<SetSquadLabelInput>,
    ) -> Result<SetSquadLabelResponse> {
        info!("Setting squad {squad} label in tournament {tournament_id}");
        let uid = require_uid(dao, &jwt_data).await?;

        let Some(mut tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(SetSquadLabelResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(SetSquadLabelResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can name squads".into(),
            )));
        }
        if tournament.entry_audience != dao::records::TournamentEntryAudienceRecord::Players {
            return Ok(SetSquadLabelResponse::ValidationError(PlainText(
                "squads only apply to a teamless tournament".into(),
            )));
        }
        if tournament.status != "open" && tournament.status != "in_progress" {
            return Ok(SetSquadLabelResponse::ValidationError(PlainText(format!(
                "tournament is `{}`; squads can only be renamed while it's open or in progress",
                tournament.status
            ))));
        }
        let label = dao::records::SquadLabelRecord {
            name: input.name.clone(),
            colour: input.colour.clone(),
        };
        // Once started, each squad is a tournament team and its matches show
        // the team's name and colour, so renaming the team renames the squad
        // everywhere. The label is kept in step for the entries page.
        if tournament.status == "in_progress" {
            match dao
                .set_tournament_team_label(
                    &dao::records::squad_team_id(&tournament_id, squad),
                    &label.name,
                    &label.colour,
                )
                .await
            {
                Ok(()) => {}
                Err(dao::DaoError::NotFound(_)) => {
                    return Ok(SetSquadLabelResponse::ValidationError(PlainText(format!(
                        "squad {} isn't playing in this tournament",
                        squad + 1
                    ))));
                }
                Err(e) => return Err(dao_internal(e)),
            }
        }
        dao.set_tournament_squad_label(&tournament_id, squad, &label)
            .await
            .map_err(dao_internal)?;
        tournament.squad_labels.insert(squad.to_string(), label);
        Ok(SetSquadLabelResponse::Tournament(Json(
            mapping::tournament_from_record(&tournament),
        )))
    }

    /// Withdraw an entry, or decline a request to join. Admin only (a player
    /// leaves with `POST /tournaments/:id/leave`). Only while the tournament
    /// is still `"open"`: once `start` has generated matches, an entrant's
    /// place in the bracket/fixture list can't be pulled back out.
    #[oai(
        path = "/tournaments/:tournament_id/entries/:entrant_id",
        method = "delete"
    )]
    async fn withdraw_tournament_entry(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        Path(entrant_id): Path<String>,
    ) -> Result<WithdrawTournamentEntryResponse> {
        info!("Withdrawing entry {entrant_id} from tournament {tournament_id}");
        let uid = require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(WithdrawTournamentEntryResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(WithdrawTournamentEntryResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can withdraw entries".into(),
            )));
        }
        if tournament.status != "open" {
            return Ok(WithdrawTournamentEntryResponse::ValidationError(PlainText(
                format!("tournament is `{}`, not `open`", tournament.status),
            )));
        }
        let Some(entry) = dao
            .get_tournament_entry(&tournament_id, &entrant_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(WithdrawTournamentEntryResponse::NotFound(PlainText(
                "entry not found".into(),
            )));
        };
        match dao.delete_tournament_entry(&entry).await {
            Ok(()) => Ok(WithdrawTournamentEntryResponse::Ok),
            Err(dao::DaoError::Conflict(msg)) => Ok(
                WithdrawTournamentEntryResponse::ValidationError(PlainText(msg)),
            ),
            Err(e) => Err(dao_internal(e)),
        }
    }
}
