use super::tournament_joining::tournament_open_join_to_record;
use crate::access::{AuthSchema, require_uid};
use crate::hydrate::{batch_team_metas, hydrate_side_team};
use crate::mapping::{
    dao_internal, location_to_record, match_format_sport_tag, match_format_to_record,
    match_type_tag, tournament_from_record, tournament_match_summary_from_record,
};
use crate::match_rules::MAX_SCHEDULED_START_IN_PAST;
use crate::models::{
    CreateTournamentInput, SetTournamentMaxEntriesInput, Tournament, TournamentEntryAudience,
    TournamentFormat, TournamentGenerationInput, TournamentMatchPage, TournamentSeeding,
    TournamentStandings, TournamentStandingsRow,
};
use crate::pagination::{MAX_PAGE_LIMIT, page_limit};
use crate::permissions::{caller_is_tournament_admin, caller_tournament_authority_role};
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
enum CreateTournamentResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetTournamentResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetTournamentStandingsResponse {
    #[oai(status = 200)]
    Standings(Json<TournamentStandings>),

    /// Standings aren't meaningful for a knockout tournament, or a
    /// teamless one (not supported yet).
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListTournamentMatchesResponse {
    #[oai(status = 200)]
    Matches(Json<TournamentMatchPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum CancelTournamentResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    /// The tournament is already `"completed"`.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum EndTournamentResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    /// The tournament isn't a rotating one in progress.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum SetTournamentMaxResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

pub(super) struct TournamentsApi;

#[OpenApi]
impl TournamentsApi {
    /// Create a tournament. Entries come afterwards: an admin adds them
    /// (`POST /tournaments/:id/entries`), or players join themselves (`POST
    /// /tournaments/:id/join`) through a join link or the open-join policy.
    /// The match list is generated once an admin calls `start`.
    #[oai(path = "/tournaments", method = "post")]
    async fn create_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateTournamentInput>,
    ) -> Result<CreateTournamentResponse> {
        info!("Creating tournament {}", input.name);
        let input = input.0;
        let uid = require_uid(dao, &jwt_data).await?;

        let format = match input.format {
            TournamentFormat::Knockout => dao::records::TournamentFormatRecord::Knockout,
            TournamentFormat::League => dao::records::TournamentFormatRecord::League,
            TournamentFormat::Rotating => {
                return create_rotating_tournament(dao, uid, input).await;
            }
        };
        // A supplied match_format must be for this tournament's own sport —
        // same check as `CreateMatchInput.format`.
        if let Some(fmt) = &input.match_format {
            let tag = match_format_sport_tag(fmt);
            if tag != match_type_tag(&input.match_type) {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(
                    format!(
                        "match_format is for `{tag}` but tournament is `{}`",
                        match_type_tag(&input.match_type)
                    ),
                )));
            }
        }
        let entry_audience = match input.entry_audience {
            TournamentEntryAudience::Teams => dao::records::TournamentEntryAudienceRecord::Teams,
            TournamentEntryAudience::Players => {
                dao::records::TournamentEntryAudienceRecord::Players
            }
        };
        // A teamless tournament's squads are fixed once, manually, before
        // `start` — the same shape as `MatchRecord::allow_unassigned`:
        // entrants join with no squad, the organiser assigns one via `POST
        // /tournaments/:id/entries/:entrant_id/squad`, and `start` requires
        // every accepted entry to have one. `Auto` (balance by rating/
        // games_played/wins) is designed but not built yet — refused up
        // front rather than accepted and stuck forever in `"open"`.
        let team_formation = match (entry_audience, input.team_formation.as_deref()) {
            (dao::records::TournamentEntryAudienceRecord::Teams, None) => None,
            (dao::records::TournamentEntryAudienceRecord::Teams, Some(_)) => {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(
                    "team_formation only applies when entry_audience is `players`".into(),
                )));
            }
            (dao::records::TournamentEntryAudienceRecord::Players, Some("manual")) => {
                Some(dao::records::TournamentTeamFormationRecord::Manual)
            }
            (dao::records::TournamentEntryAudienceRecord::Players, _) => {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(
                    "a teamless tournament needs team_formation: \"manual\" — \"auto\" isn't supported yet"
                        .into(),
                )));
            }
        };
        if team_formation.is_some() && input.team_formation_auto_by.is_some() {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "team_formation_auto_by only applies to team_formation: \"auto\", which isn't supported yet"
                    .into(),
            )));
        }
        if entry_audience == dao::records::TournamentEntryAudienceRecord::Teams
            && input.squad_size.is_some()
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "squad_size only applies when entry_audience is `players`".into(),
            )));
        }
        // A squad has no single seed of its own (its members might each
        // have one, but that doesn't resolve to a squad order) — manual
        // seeding only makes sense for `Teams`.
        if entry_audience == dao::records::TournamentEntryAudienceRecord::Players
            && input.seeding == TournamentSeeding::Manual
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "a teamless tournament only supports seeding: \"random\" — squads have no single seed"
                    .into(),
            )));
        }
        if let Some(frequency) = &input.frequency
            && !matches!(
                frequency.as_str(),
                "weekly" | "fortnightly" | "monthly" | "yearly"
            )
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                format!(
                    "frequency `{frequency}` must be one of weekly, fortnightly, monthly, yearly"
                ),
            )));
        }
        if let Some(weekday) = input.weekday
            && weekday > 6
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "weekday must be 0..=6 (0 = Sunday .. 6 = Saturday)".to_string(),
            )));
        }
        let Ok(timezone) = input.timezone.parse::<chrono_tz::Tz>() else {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                format!(
                    "timezone `{}` is not a recognised IANA timezone name",
                    input.timezone
                ),
            )));
        };
        use chrono::Datelike;
        let first_local = input.first_round_starts_at.with_timezone(&timezone);
        let starts_at_weekday = first_local.weekday().num_days_from_sunday() as u8;
        if let Some(weekday) = input.weekday
            && starts_at_weekday != weekday
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                format!(
                    "first_round_starts_at falls on weekday {starts_at_weekday}, not the configured weekday {weekday}"
                ),
            )));
        }
        if input.first_round_starts_at <= chrono::Utc::now() - MAX_SCHEDULED_START_IN_PAST {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                format!(
                    "first_round_starts_at can't be more than {} hours in the past",
                    MAX_SCHEDULED_START_IN_PAST.num_hours()
                ),
            )));
        }
        if input.min_teams < 2 {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "min_teams must be at least 2".to_string(),
            )));
        }
        if let Some(max) = input.max_teams
            && max < input.min_teams
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "max_teams can't be less than min_teams".to_string(),
            )));
        }
        // `generation` only applies to League — Knockout always
        // auto-generates its bracket, so there's nothing for it to choose
        // (James, 2026-11-09: "for knockout we can keep it as is").
        let generation = match (format, &input.generation) {
            (dao::records::TournamentFormatRecord::Rotating, _) => unreachable!(
                "rotating tournaments are handled by `create_rotating_tournament` earlier in this function and never reach this point"
            ),
            (dao::records::TournamentFormatRecord::Knockout, None) => {
                dao::records::TournamentGenerationRecord::RoundRobin { times: 1 }
            }
            (dao::records::TournamentFormatRecord::Knockout, Some(_)) => {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(
                    "generation only applies to a league tournament — a knockout tournament always generates its bracket automatically"
                        .into(),
                )));
            }
            (dao::records::TournamentFormatRecord::League, None) => {
                dao::records::TournamentGenerationRecord::RoundRobin { times: 1 }
            }
            (
                dao::records::TournamentFormatRecord::League,
                Some(TournamentGenerationInput::Manual(_)),
            ) => dao::records::TournamentGenerationRecord::Manual,
            (
                dao::records::TournamentFormatRecord::League,
                Some(TournamentGenerationInput::RoundRobin(r)),
            ) => {
                if r.times < 1 {
                    return Ok(CreateTournamentResponse::ValidationError(PlainText(
                        "generation.times must be at least 1".into(),
                    )));
                }
                dao::records::TournamentGenerationRecord::RoundRobin { times: r.times }
            }
        };
        let open_join =
            match tournament_open_join_to_record(entry_audience, input.open_join.as_ref()) {
                Ok(p) => p,
                Err(msg) => return Ok(CreateTournamentResponse::ValidationError(PlainText(msg))),
            };
        let now = now_iso();
        let tournament_id = new_id();
        let tournament = dao::records::TournamentRecord {
            id: tournament_id,
            created_by_user_id: uid.clone(),
            name: input.name,
            description: input.description,
            match_type: match_type_tag(&input.match_type).to_string(),
            format,
            match_format: input.match_format.as_ref().map(match_format_to_record),
            status: "open".to_string(),
            entry_audience,
            team_formation,
            squad_size: input.squad_size,
            min_teams: input.min_teams,
            // For a teamless tournament `max_teams` would cap players, not
            // squads, so it is only kept when entries are teams.
            max_teams: if entry_audience == dao::records::TournamentEntryAudienceRecord::Teams {
                input.max_teams
            } else {
                None
            },
            location: input.location.as_ref().map(location_to_record),
            frequency: input.frequency.unwrap_or_else(|| "weekly".to_string()),
            weekday: input.weekday.unwrap_or(starts_at_weekday),
            first_round_starts_at: input
                .first_round_starts_at
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            timezone: input.timezone,
            points_win: input.points_win.unwrap_or(3),
            points_draw: input.points_draw.unwrap_or(0),
            points_loss: input.points_loss.unwrap_or(0),
            seeding: match input.seeding {
                TournamentSeeding::Random => dao::records::TournamentSeedingRecord::Random,
                TournamentSeeding::Manual => dao::records::TournamentSeedingRecord::Manual,
            },
            generation,
            next_round: 0,
            entry_count: 0,
            authority: std::collections::HashMap::from([(
                uid,
                dao::records::MatchPlayerRole::Owner,
            )]),
            squad_labels: std::collections::HashMap::new(),
            open_join,
            created_at: now,
        };

        match dao.create_tournament(&tournament).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        Ok(CreateTournamentResponse::Tournament(Json(
            tournament_from_record(&tournament),
        )))
    }

    /// Fetch a tournament by id. Read-only, no authority check — same
    /// posture as `GET /match-series/:id`.
    #[oai(path = "/tournaments/:tournament_id", method = "get")]
    async fn get_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<GetTournamentResponse> {
        info!("Getting tournament {tournament_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(record) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(GetTournamentResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        let mut tournament = tournament_from_record(&record);
        tournament.viewer_role = caller_tournament_authority_role(&record, &uid)
            .map(crate::mapping::match_player_role_from_record);
        tournament.viewer_entry_status = dao
            .get_tournament_entry(&tournament_id, &uid)
            .await
            .map_err(dao_internal)?
            .map(|e| e.status);
        Ok(GetTournamentResponse::Tournament(Json(tournament)))
    }

    /// League standings, computed on read from the tournament's generated
    /// matches (via their GSI1 `TMATCHES#<id>` projection — see
    /// `Dao::list_tournament_matches`) rather than denormalized: a
    /// tournament has at most a few dozen matches, so summing on every read
    /// is cheap and can never drift from the matches themselves. Every
    /// confirmed match counts, win/draw/loss read straight off
    /// `MatchRecord::confirmed_score::winner_side_id` (no side is
    /// unaccounted for, since every tournament side is team-linked).
    #[oai(path = "/tournaments/:tournament_id/standings", method = "get")]
    async fn get_tournament_standings(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<GetTournamentStandingsResponse> {
        info!("Getting standings for tournament {tournament_id}");
        require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(GetTournamentStandingsResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if tournament.format == dao::records::TournamentFormatRecord::Knockout {
            return Ok(GetTournamentStandingsResponse::ValidationError(PlainText(
                "standings only apply to a league or rotating tournament".into(),
            )));
        }
        let rotating = tournament.format == dao::records::TournamentFormatRecord::Rotating;

        let mut rows: HashMap<String, TournamentStandingsRow> = HashMap::new();
        // Guests in a rotating tournament, by match player id.
        let mut guest_names: HashMap<String, String> = HashMap::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = dao
                .list_tournament_matches(&tournament_id, cursor.as_deref(), 50)
                .await
                .map_err(dao_internal)?;
            for m in &page.items {
                let Some(confirmed) = &m.confirmed_score else {
                    continue;
                };
                // A league standing is per team. A rotating tournament has
                // no teams, so each row is a player (`entrant_id` is their
                // user id) credited with their side's result in every round
                // they played.
                let team_ids: Vec<(String, String)> = if rotating {
                    dao.get_match(&m.id)
                        .await
                        .map_err(dao_internal)?
                        .map(|agg| {
                            agg.players
                                .iter()
                                .filter(|p| p.has_joined())
                                .filter_map(|p| {
                                    let key = match &p.user_id {
                                        Some(user_id) => user_id.clone(),
                                        None => {
                                            guest_names.insert(
                                                p.player_id.clone(),
                                                p.display_name.clone().unwrap_or_default(),
                                            );
                                            p.player_id.clone()
                                        }
                                    };
                                    Some((p.side_id.clone()?, key))
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    m.sides
                        .values()
                        .filter_map(|s| s.team_id.as_ref().map(|t| (s.side_id.clone(), t.clone())))
                        .collect()
                };
                for (_, team_id) in &team_ids {
                    rows.entry(team_id.clone())
                        .or_insert(TournamentStandingsRow {
                            entrant_id: team_id.clone(),
                            display_name: guest_names.get(team_id).cloned(),
                            played: 0,
                            won: 0,
                            drawn: 0,
                            lost: 0,
                            points: 0,
                        });
                }
                match &confirmed.winner_side_id {
                    Some(winner_side_id) => {
                        for (side_id, team_id) in &team_ids {
                            let row = rows.get_mut(team_id).unwrap();
                            row.played += 1;
                            if side_id == winner_side_id {
                                row.won += 1;
                                row.points += tournament.points_win;
                            } else {
                                row.lost += 1;
                                row.points += tournament.points_loss;
                            }
                        }
                    }
                    None => {
                        for (_, team_id) in &team_ids {
                            let row = rows.get_mut(team_id).unwrap();
                            row.played += 1;
                            row.drawn += 1;
                            row.points += tournament.points_draw;
                        }
                    }
                }
            }
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }

        // Everyone in a rotating tournament's pool is on the table, even
        // before their first round.
        if rotating {
            let mut cursor: Option<String> = None;
            loop {
                let page = dao
                    .list_tournament_entries(&tournament_id, cursor.as_deref(), 50)
                    .await
                    .map_err(dao_internal)?;
                for e in page.items.iter().filter(|e| e.status == "accepted") {
                    let row = rows
                        .entry(e.entrant_id.clone())
                        .or_insert(TournamentStandingsRow {
                            entrant_id: e.entrant_id.clone(),
                            display_name: None,
                            played: 0,
                            won: 0,
                            drawn: 0,
                            lost: 0,
                            points: 0,
                        });
                    if e.display_name.is_some() {
                        row.display_name = e.display_name.clone();
                    }
                }
                match page.next_cursor {
                    Some(c) => cursor = Some(c),
                    None => break,
                }
            }
        }

        let mut rows: Vec<TournamentStandingsRow> = rows.into_values().collect();
        // Rows come out of a HashMap, so ties need a full tie-break to keep
        // the table in the same order on every read.
        rows.sort_by(|a, b| {
            b.points
                .cmp(&a.points)
                .then(b.won.cmp(&a.won))
                .then(a.played.cmp(&b.played))
                .then_with(|| {
                    let name = |r: &TournamentStandingsRow| {
                        r.display_name.clone().unwrap_or_default().to_lowercase()
                    };
                    name(a).cmp(&name(b))
                })
                .then_with(|| a.entrant_id.cmp(&b.entrant_id))
        });
        Ok(GetTournamentStandingsResponse::Standings(Json(
            TournamentStandings { rows },
        )))
    }

    /// List a tournament's generated matches (knockout bracket or league
    /// fixtures), via their GSI1 `TMATCHES#<id>` projection — same source
    /// `get_tournament_standings` sums over, just returned per-match instead
    /// of aggregated. Each match's full detail (roster, live scoring, …) is
    /// still at `GET /matches/{id}`; this is only what a bracket/fixtures
    /// list view needs. Read-only, no authority check.
    #[oai(path = "/tournaments/:tournament_id/matches", method = "get")]
    async fn list_tournament_matches(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`. Omit for the first page.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTournamentMatchesResponse> {
        info!("Listing matches of tournament {tournament_id}");
        require_uid(dao, &jwt_data).await?;
        if dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListTournamentMatchesResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        }
        let page = dao
            .list_tournament_matches(&tournament_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        // Sides refer to teams (and squads to their tournament teams) by id,
        // so fill in names, logos and colours the same way match views do.
        let team_ids: Vec<String> = page
            .items
            .iter()
            .flat_map(|m| m.sides.values().filter_map(|s| s.team_id.clone()))
            .collect();
        let team_metas = batch_team_metas(dao, &team_ids).await?;
        let items = page
            .items
            .iter()
            .map(|m| {
                let mut summary = tournament_match_summary_from_record(m);
                for side in &mut summary.sides {
                    hydrate_side_team(side, &team_metas);
                }
                summary
            })
            .collect();
        Ok(ListTournamentMatchesResponse::Matches(Json(
            TournamentMatchPage {
                items,
                next_cursor: page.next_cursor,
            },
        )))
    }

    /// Change how many entries the tournament takes, or remove the cap with
    /// `null`. Organiser-only; can't go below the entries already in.
    #[oai(path = "/tournaments/:tournament_id/max-entries", method = "put")]
    async fn set_tournament_max_entries(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        input: Json<SetTournamentMaxEntriesInput>,
    ) -> Result<SetTournamentMaxResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(SetTournamentMaxResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(SetTournamentMaxResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can change the maximum".into(),
            )));
        }
        if !matches!(tournament.status.as_str(), "open" | "in_progress") {
            return Ok(SetTournamentMaxResponse::ValidationError(PlainText(
                format!("tournament is already `{}`", tournament.status),
            )));
        }
        if let Some(max) = input.max_entries
            && (max < tournament.min_teams || (max as u64) < tournament.entry_count)
        {
            return Ok(SetTournamentMaxResponse::ValidationError(PlainText(
                format!(
                    "the maximum can't be below the minimum ({}) or the {} entries already in",
                    tournament.min_teams, tournament.entry_count
                ),
            )));
        }
        dao.set_tournament_max_teams(&tournament_id, input.max_entries)
            .await
            .map_err(dao_internal)?;
        let tournament = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
            .unwrap_or(tournament);
        Ok(SetTournamentMaxResponse::Tournament(Json(
            tournament_from_record(&tournament),
        )))
    }

    /// Cancel a tournament (organiser-only), along with every match of it
    /// that hasn't been completed. Completed matches keep their results.
    /// Safe to repeat: cancelling a cancelled tournament cancels any match
    /// still left over.
    #[oai(path = "/tournaments/:tournament_id/cancel", method = "post")]
    async fn cancel_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<CancelTournamentResponse> {
        info!("Cancelling tournament {tournament_id}");
        let uid = require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(CancelTournamentResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(CancelTournamentResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can cancel it".into(),
            )));
        }
        if tournament.status == "completed" {
            return Ok(CancelTournamentResponse::ValidationError(PlainText(
                "tournament is already `completed`".into(),
            )));
        }
        // The tournament goes first, so no new round can be added while its
        // matches are being cancelled.
        if tournament.status != "cancelled" {
            dao.set_tournament_status(&tournament_id, &tournament.status, "cancelled")
                .await
                .map_err(dao_internal)?;
        }
        let tournament = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
            .unwrap_or(tournament);
        // The status write is skipped if something else moved the status first.
        if tournament.status != "cancelled" {
            return Ok(CancelTournamentResponse::ValidationError(PlainText(
                format!("tournament is now `{}`, try again", tournament.status),
            )));
        }
        cancel_unfinished_matches(dao, &tournament_id).await?;
        Ok(CancelTournamentResponse::Tournament(Json(
            tournament_from_record(&tournament),
        )))
    }

    /// End a rotating tournament (organiser-only): no more rounds can be
    /// added and the table is final. Fixture tournaments finish on their own
    /// when their last match does.
    #[oai(path = "/tournaments/:tournament_id/end", method = "post")]
    async fn end_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<EndTournamentResponse> {
        info!("Ending tournament {tournament_id}");
        let uid = require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(EndTournamentResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(EndTournamentResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can end it".into(),
            )));
        }
        if !matches!(
            tournament.format,
            dao::records::TournamentFormatRecord::Rotating
        ) || tournament.status != "in_progress"
        {
            return Ok(EndTournamentResponse::ValidationError(PlainText(
                "only a rotating tournament that is in progress can be ended".into(),
            )));
        }
        dao.set_tournament_status(&tournament_id, "in_progress", "completed")
            .await
            .map_err(dao_internal)?;
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(EndTournamentResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        Ok(EndTournamentResponse::Tournament(Json(
            tournament_from_record(&tournament),
        )))
    }
}

/// Creates a rotating tournament: no entries and no generated fixtures. It
/// starts `open`; once the organiser starts it (`POST /tournaments/{id}/start`)
/// they add each round as a match (`POST /matches` with `tournament_id`),
/// picking the sides each time.
async fn cancel_unfinished_matches(dao: &dao::Dao, tournament_id: &str) -> Result<()> {
    let mut cursor: Option<String> = None;
    loop {
        let page = dao
            .list_tournament_matches(tournament_id, cursor.as_deref(), MAX_PAGE_LIMIT)
            .await
            .map_err(dao_internal)?;
        for match_ in page.items {
            dao.cancel_unfinished_match(&match_.id)
                .await
                .map_err(dao_internal)?;
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => return Ok(()),
        }
    }
}

async fn create_rotating_tournament(
    dao: &dao::Dao,
    uid: String,
    input: CreateTournamentInput,
) -> Result<CreateTournamentResponse> {
    let invalid = |msg: &str| {
        Ok(CreateTournamentResponse::ValidationError(PlainText(
            msg.into(),
        )))
    };
    if let Some(fmt) = &input.match_format {
        let tag = match_format_sport_tag(fmt);
        if tag != match_type_tag(&input.match_type) {
            return invalid(&format!(
                "match_format is for `{tag}` but tournament is `{}`",
                match_type_tag(&input.match_type)
            ));
        }
    }
    if input.entry_audience != TournamentEntryAudience::Players {
        return invalid(
            "a rotating tournament is between players, so entry_audience must be `players`",
        );
    }
    if input.team_formation.is_some() || input.generation.is_some() {
        return invalid(
            "team_formation and generation don't apply to a rotating tournament: it has no squads or fixtures",
        );
    }
    let Ok(timezone) = input.timezone.parse::<chrono_tz::Tz>() else {
        return invalid(&format!(
            "timezone `{}` is not a recognised IANA timezone name",
            input.timezone
        ));
    };
    use chrono::Datelike;
    let weekday = input
        .first_round_starts_at
        .with_timezone(&timezone)
        .weekday()
        .num_days_from_sunday() as u8;
    if let Some(max) = input.max_teams
        && max < 2
    {
        return Ok(CreateTournamentResponse::ValidationError(PlainText(
            "a rotating tournament's maximum must be at least 2 players".to_string(),
        )));
    }
    if input.squad_size == Some(0) {
        return invalid("a rotating tournament's players per side must be at least 1");
    }
    let open_join = match tournament_open_join_to_record(
        dao::records::TournamentEntryAudienceRecord::Players,
        input.open_join.as_ref(),
    ) {
        Ok(p) => p,
        Err(msg) => return invalid(&msg),
    };
    let tournament = dao::records::TournamentRecord {
        id: new_id(),
        created_by_user_id: uid.clone(),
        name: input.name,
        description: input.description,
        match_type: match_type_tag(&input.match_type).to_string(),
        format: dao::records::TournamentFormatRecord::Rotating,
        match_format: input.match_format.as_ref().map(match_format_to_record),
        status: "open".to_string(),
        entry_audience: dao::records::TournamentEntryAudienceRecord::Players,
        team_formation: None,
        squad_size: input.squad_size,
        min_teams: 2,
        max_teams: input.max_teams,
        location: input.location.as_ref().map(location_to_record),
        frequency: "weekly".to_string(),
        weekday,
        first_round_starts_at: input
            .first_round_starts_at
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        timezone: input.timezone,
        points_win: 1,
        points_draw: 0,
        points_loss: 0,
        seeding: dao::records::TournamentSeedingRecord::Random,
        generation: dao::records::TournamentGenerationRecord::Manual,
        next_round: 0,
        entry_count: 0,
        authority: std::collections::HashMap::from([(uid, dao::records::MatchPlayerRole::Owner)]),
        squad_labels: std::collections::HashMap::new(),
        open_join,
        created_at: now_iso(),
    };
    match dao.create_tournament(&tournament).await {
        Ok(()) => {}
        Err(dao::DaoError::Conflict(msg)) => {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(msg)));
        }
        Err(e) => return Err(dao_internal(e)),
    }
    Ok(CreateTournamentResponse::Tournament(Json(
        tournament_from_record(&tournament),
    )))
}
