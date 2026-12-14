use crate::access::{AuthSchema, require_uid};
use crate::mapping;
use crate::mapping::{dao_internal, tournament_from_record};
use crate::models::Tournament;
use crate::permissions::caller_is_tournament_admin;
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use std::collections::HashMap;
use tracing::info;

/// One member of a teamless tournament's squad: a player with an account, or
/// a guest (`guest_name`), whose entry id is their player id in every match.
#[derive(Clone)]
struct SquadMember {
    entrant_id: String,
    guest_name: Option<String>,
}

impl SquadMember {
    fn user_id(&self) -> Option<String> {
        match self.guest_name {
            Some(_) => None,
            None => Some(self.entrant_id.clone()),
        }
    }

    fn player_id(&self) -> String {
        match self.guest_name {
            Some(_) => self.entrant_id.clone(),
            None => new_id(),
        }
    }
}

#[derive(ApiResponse)]
enum StartTournamentResponse {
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

pub(super) struct StartTournamentApi;

#[OpenApi]
impl StartTournamentApi {
    /// Generate every match upfront from the accepted entry list (knockout
    /// bracket or league fixture list — see `agon_services_core::tournament`) and
    /// flip the tournament to `"in_progress"`. Synchronous: real tournament
    /// sizes are small (tens of matches at most), so this doesn't need the
    /// rolling-window async machinery `agon_worker`'s `materialize_series`
    /// uses for an open-ended series.
    #[oai(path = "/tournaments/:tournament_id/start", method = "post")]
    async fn start_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<StartTournamentResponse> {
        info!("Starting tournament {tournament_id}");
        let uid = require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(StartTournamentResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(StartTournamentResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can start it".into(),
            )));
        }
        if tournament.status != "open" {
            return Ok(StartTournamentResponse::ValidationError(PlainText(
                format!("tournament is `{}`, not `open`", tournament.status),
            )));
        }
        // A rotating tournament has no entries or fixtures to generate:
        // starting it just opens it up for rounds to be added.
        if tournament.format == dao::records::TournamentFormatRecord::Rotating {
            if tournament.entry_count < 2 {
                return Ok(StartTournamentResponse::ValidationError(PlainText(
                    format!(
                        "need at least 2 players to start (have {})",
                        tournament.entry_count
                    ),
                )));
            }
            dao.set_tournament_status(&tournament_id, "open", "in_progress")
                .await
                .map_err(dao_internal)?;
            let tournament = dao
                .get_tournament(&tournament_id)
                .await
                .map_err(dao_internal)?
                .unwrap_or(tournament);
            return Ok(StartTournamentResponse::Tournament(Json(
                tournament_from_record(&tournament),
            )));
        }
        let mut entries: Vec<dao::records::TournamentEntryRecord> = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = dao
                .list_tournament_entries(&tournament_id, cursor.as_deref(), 50)
                .await
                .map_err(dao_internal)?;
            entries.extend(page.items.into_iter().filter(|e| e.status == "accepted"));
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }

        // Filled only for a teamless tournament: each squad's team (see
        // `squad_team_id`) with its members. The teams are created below,
        // once every squad has validated.
        let mut squad_teams: Vec<(dao::records::TeamRecord, Vec<SquadMember>)> = Vec::new();

        let ordered: Vec<String> = match tournament.entry_audience {
            dao::records::TournamentEntryAudienceRecord::Teams => {
                if (entries.len() as u32) < tournament.min_teams {
                    return Ok(StartTournamentResponse::ValidationError(PlainText(
                        format!(
                            "need at least {} accepted entries to start (have {})",
                            tournament.min_teams,
                            entries.len()
                        ),
                    )));
                }
                if tournament.seeding == dao::records::TournamentSeedingRecord::Manual {
                    if entries.iter().any(|e| e.seed.is_none()) {
                        return Ok(StartTournamentResponse::ValidationError(PlainText(
                            "manual seeding requires every accepted entry to have a seed".into(),
                        )));
                    }
                    let mut sorted = entries;
                    sorted.sort_by_key(|e| e.seed.unwrap());
                    sorted.into_iter().map(|e| e.entrant_id).collect()
                } else {
                    let ids: Vec<String> = entries.into_iter().map(|e| e.entrant_id).collect();
                    agon_services_core::tournament::random_seed_order(&ids)
                }
            }
            // A teamless tournament's squads are fixed once, manually (see
            // `AssignTournamentEntrySquadInput`), then run through the same
            // generation as a team-entry tournament, knockout or league
            // alike. A squad's roster carries forward through the bracket
            // via `agon_worker::handlers::tournament`'s
            // `fill_tournament_bracket_squad_side` path (there's no real
            // team to auto-join from, so it copies the actual players
            // across explicitly).
            dao::records::TournamentEntryAudienceRecord::Players => {
                if entries.iter().any(|e| e.squad.is_none()) {
                    return Ok(StartTournamentResponse::ValidationError(PlainText(
                        "every accepted entry needs a squad assignment before starting".into(),
                    )));
                }
                let mut by_squad: std::collections::BTreeMap<u32, Vec<SquadMember>> =
                    Default::default();
                for e in entries {
                    by_squad
                        .entry(e.squad.unwrap())
                        .or_default()
                        .push(SquadMember {
                            entrant_id: e.entrant_id,
                            guest_name: e.display_name,
                        });
                }
                if (by_squad.len() as u32) < tournament.min_teams {
                    return Ok(StartTournamentResponse::ValidationError(PlainText(
                        format!(
                            "need at least {} squads to start (have {})",
                            tournament.min_teams,
                            by_squad.len()
                        ),
                    )));
                }
                let now = now_iso();
                for (squad_num, members) in by_squad {
                    let Some(label) = tournament.squad_label(squad_num) else {
                        return Ok(StartTournamentResponse::ValidationError(PlainText(
                            format!(
                                "squad {} has no name/colour yet — set it on the entries page",
                                squad_num + 1
                            ),
                        )));
                    };
                    let team = dao::records::TeamRecord {
                        id: dao::records::squad_team_id(&tournament_id, squad_num),
                        name: label.name.clone(),
                        logo_url: None,
                        invite_token: None,
                        follower_count: 0,
                        created_at: now.clone(),
                        colour: Some(label.colour.clone()),
                        tournament_id: Some(tournament_id.clone()),
                        // A squad's sides set team join explicitly, and
                        // its sport is the tournament's — neither setting
                        // is read for a tournament team.
                        sports: Vec::new(),
                        members_join_default: false,
                    };
                    squad_teams.push((team, members));
                }
                // `seeding` is forced to `"random"` for a teamless
                // tournament at creation — a squad has no single seed.
                let ids: Vec<String> = squad_teams.iter().map(|(t, _)| t.id.clone()).collect();
                agon_services_core::tournament::random_seed_order(&ids)
            }
        };

        // Each squad becomes a tournament team (hidden outside the
        // tournament; see `Dao::create_tournament_team`). The ids are
        // deterministic, so a start retried after a partial failure finds the
        // teams already there and reuses them.
        for (team, members) in &squad_teams {
            let now = now_iso();
            let records: Vec<dao::records::TeamMemberRecord> = members
                .iter()
                .map(|member| dao::records::TeamMemberRecord {
                    team_id: team.id.clone(),
                    membership_id: new_id(),
                    user_id: member.user_id(),
                    display_name: member.guest_name.clone(),
                    role: "member".into(),
                    invitation: None,
                    created_at: now.clone(),
                })
                .collect();
            let created = dao
                .create_tournament_team(team, &records)
                .await
                .map_err(dao_internal)?;
            if !created {
                info!("squad team {} already exists; reusing it", team.id);
            }
        }
        let squad_members: HashMap<String, Vec<SquadMember>> = squad_teams
            .into_iter()
            .map(|(team, members)| (team.id, members))
            .collect();

        let first_round_starts_at = mapping::parse_ts(&tournament.first_round_starts_at);

        // Every generated match starts at the same time for now — picking a
        // real per-round/per-matchday cadence (recurring weekly slots, or
        // auto-filling a day's available window) is still being designed
        // (2026-11-09, "how do you create a tournament" thread); until then
        // the organiser nudges each match's actual time on the existing
        // edit-match page as the tournament is played.
        let round_starts_at = |_round: u32| -> String {
            first_round_starts_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };

        let team_side = |team_id: &str| -> dao::records::MatchSideRecord {
            dao::records::MatchSideRecord {
                side_id: new_id(),
                team_id: Some(team_id.to_string()),
                name: None,
                colour: None,
                max_players: None,
                team_join_enabled: true,
                open_join_enabled: false,
                open_join: None,
                max_open_spots: None,
                open_joined_count: 0,
                player_count: 0,
                roster_preview: Vec::new(),
            }
        };
        let tbd_side = || -> dao::records::MatchSideRecord {
            dao::records::MatchSideRecord {
                side_id: new_id(),
                team_id: None,
                name: Some("TBD".to_string()),
                colour: None,
                max_players: None,
                team_join_enabled: false,
                open_join_enabled: false,
                open_join: None,
                max_open_spots: None,
                open_joined_count: 0,
                player_count: 0,
                roster_preview: Vec::new(),
            }
        };
        // A match's two sides, plus the roster players to seed it with —
        // shared by both knockout and league generation below. For `Teams`,
        // a side joins via its own real team (no player records needed up
        // front — same as every other team-linked side). For a teamless
        // tournament's fixed squad, there's no real team to auto-join from,
        // so its members are added directly, same shape as an organiser
        // adding a player to an ordinary match (`invitation: None` —
        // already in, no accept step).
        let make_entrant_side = |entrant_id: &str| -> (
            dao::records::MatchSideRecord,
            Vec<dao::records::MatchPlayerRecord>,
        ) {
            match tournament.entry_audience {
                dao::records::TournamentEntryAudienceRecord::Teams => {
                    (team_side(entrant_id), Vec::new())
                }
                dao::records::TournamentEntryAudienceRecord::Players => {
                    // The squad's tournament team. Its name and colour come
                    // from the team at read time, so renaming the squad
                    // later updates every match. Team join stays off: the
                    // roster is the squad's members, added below.
                    let side = dao::records::MatchSideRecord {
                        side_id: new_id(),
                        team_id: Some(entrant_id.to_string()),
                        name: None,
                        colour: None,
                        max_players: None,
                        team_join_enabled: false,
                        open_join_enabled: false,
                        open_join: None,
                        max_open_spots: None,
                        open_joined_count: 0,
                        player_count: 0,
                        roster_preview: Vec::new(),
                    };
                    let players = squad_members
                        .get(entrant_id)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|member| dao::records::MatchPlayerRecord {
                            player_id: member.player_id(),
                            user_id: member.user_id(),
                            display_name: member.guest_name,
                            side_id: Some(side.side_id.clone()),
                            is_member_of_team: None,
                            invitation: None,
                            joined_via: None,
                        })
                        .collect();
                    (side, players)
                }
            }
        };

        let build_match =
            |match_id: String,
             round: u32,
             slot: u32,
             sides: std::collections::HashMap<String, dao::records::MatchSideRecord>|
             -> dao::records::MatchRecord {
                dao::records::MatchRecord {
                    id: match_id,
                    created_by_user_id: uid.clone(),
                    name: tournament.name.clone(),
                    description: tournament.description.clone(),
                    match_type: tournament.match_type.clone(),
                    status: "scheduled".to_string(),
                    starts_at: round_starts_at(round),
                    allow_unassigned: true,
                    total_player_count: 0,
                    location: tournament.location.clone(),
                    series_id: None,
                    tournament_id: Some(tournament_id.clone()),
                    tournament_round: Some(dao::records::TournamentRoundInfo { round, slot }),
                    header_photos: Vec::new(),
                    sides,
                    confirmed_score: None,
                    pending_score: None,
                    like_count: 0,
                    comment_count: 0,
                    live_seq: 0,
                    live_tip_seq: None,
                    format: tournament.match_format.clone(),
                    ranked: false,
                    authority: tournament.authority.clone(),
                    side_authority: std::collections::HashMap::new(),
                    open_join: None,
                    open_joined_count: 0,
                    created_at: now_iso(),
                }
            };

        let knockout_side_record = |side: &agon_services_core::tournament::KnockoutSide| match side
        {
            agon_services_core::tournament::KnockoutSide::Entrant(entrant_id) => {
                make_entrant_side(entrant_id)
            }
            agon_services_core::tournament::KnockoutSide::Tbd(_) => (tbd_side(), Vec::new()),
        };

        match tournament.format {
            // Handled before any entries are read, so never reached.
            dao::records::TournamentFormatRecord::Rotating => {}
            dao::records::TournamentFormatRecord::Knockout => {
                let plan = agon_services_core::tournament::plan_knockout_bracket(&ordered);
                let minted: HashMap<String, String> = plan
                    .matches
                    .iter()
                    .map(|m| (m.id.clone(), new_id()))
                    .collect();
                let resolved =
                    agon_services_core::tournament::knockout_placeholder_to_real_id(&plan, &minted);

                let mut side_ids_by_match: HashMap<String, (String, String)> = HashMap::new();
                for m in &resolved.matches {
                    let (side_a, players_a) = knockout_side_record(&m.side_a);
                    let (side_b, players_b) = knockout_side_record(&m.side_b);
                    side_ids_by_match.insert(
                        m.id.clone(),
                        (side_a.side_id.clone(), side_b.side_id.clone()),
                    );
                    let mut sides = std::collections::HashMap::new();
                    sides.insert(side_a.side_id.clone(), side_a);
                    sides.insert(side_b.side_id.clone(), side_b);
                    let mut players = players_a;
                    players.extend(players_b);
                    let match_record = build_match(m.id.clone(), m.round, m.slot, sides);
                    match dao.create_match(&match_record, &players).await {
                        Ok(()) => {}
                        Err(dao::DaoError::Conflict(msg)) => {
                            return Ok(StartTournamentResponse::ValidationError(PlainText(msg)));
                        }
                        Err(e) => return Err(dao_internal(e)),
                    }
                }
                for (from, into, side_char) in &resolved.edges {
                    let (side_id_a, side_id_b) = side_ids_by_match
                        .get(into)
                        .expect("every edge target was just created above");
                    let target_side_id = if *side_char == 'A' {
                        side_id_a.clone()
                    } else {
                        side_id_b.clone()
                    };
                    dao.create_tournament_bracket_edge(
                        &dao::records::TournamentBracketEdgeRecord {
                            tournament_id: tournament_id.clone(),
                            match_id: from.clone(),
                            winner_feeds_into_match_id: Some(into.clone()),
                            winner_feeds_into_side: Some(target_side_id),
                        },
                    )
                    .await
                    .map_err(dao_internal)?;
                }
            }
            dao::records::TournamentFormatRecord::League => {
                // `Manual` creates nothing here, or ever afterwards — every
                // match is added by hand via `POST /matches` with
                // `tournament_id` set (see `create_match`'s tournament-match
                // handling). `RoundRobin { times }` generates the ordinary
                // round-robin fixture list, repeated `times` times with each
                // repeat's rounds offset so they don't collide with the
                // previous pass's.
                let times = match tournament.generation {
                    dao::records::TournamentGenerationRecord::Manual => 0,
                    dao::records::TournamentGenerationRecord::RoundRobin { times } => times,
                };
                let fixtures = agon_services_core::tournament::round_robin_fixtures(ordered.len());
                for rep in 0..times {
                    for (round_offset, matchday) in fixtures.iter().enumerate() {
                        let round = rep * fixtures.len() as u32 + round_offset as u32;
                        for (slot, (a_idx, b_idx)) in matchday.iter().enumerate() {
                            let (side_a, players_a) = make_entrant_side(&ordered[*a_idx]);
                            let (side_b, players_b) = make_entrant_side(&ordered[*b_idx]);
                            let mut sides = std::collections::HashMap::new();
                            sides.insert(side_a.side_id.clone(), side_a);
                            sides.insert(side_b.side_id.clone(), side_b);
                            let mut players = players_a;
                            players.extend(players_b);
                            let match_record = build_match(new_id(), round, slot as u32, sides);
                            match dao.create_match(&match_record, &players).await {
                                Ok(()) => {}
                                Err(dao::DaoError::Conflict(msg)) => {
                                    return Ok(StartTournamentResponse::ValidationError(
                                        PlainText(msg),
                                    ));
                                }
                                Err(e) => return Err(dao_internal(e)),
                            }
                        }
                    }
                }
            }
        }

        dao.set_tournament_status(&tournament_id, "open", "in_progress")
            .await
            .map_err(dao_internal)?;
        let tournament = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
            .unwrap_or(tournament);
        Ok(StartTournamentResponse::Tournament(Json(
            tournament_from_record(&tournament),
        )))
    }
}
