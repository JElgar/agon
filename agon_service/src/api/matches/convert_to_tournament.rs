use crate::access::require_uid;
use crate::assets::Assets;
use crate::auth::JwtClaims;
use crate::hydrate::{hydrate_match, tournaments_for_matches};
use crate::mapping::{
    dao_internal, is_live_scored_sport, match_from_records, match_player_role_from_record,
    match_score_from_record, score_side_ids, score_to_record, tournament_from_record,
};
use crate::match_rules::submitted_winner;
use crate::media::sign_match_headers;
use crate::models::{ConvertMatchToTournamentInput, Match, Tournament};
use crate::permissions::caller_match_authority_role;
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::http::StatusCode;
use poem::{Error, Result};
use poem_openapi::ApiResponse;
use poem_openapi::payload::{Json, PlainText};
use std::collections::HashMap;
use tracing::info;

#[derive(ApiResponse)]
pub(super) enum ConvertMatchToTournamentResponse {
    /// The next round's match.
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// Only a match's owner or an admin can convert it.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The match or tournament changed, or the roster cannot fit in this round.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

pub(super) async fn convert_match_to_tournament(
    dao: &dao::Dao,
    assets: &Assets,
    jwt_data: JwtClaims,
    match_id: String,
    input: ConvertMatchToTournamentInput,
) -> Result<ConvertMatchToTournamentResponse> {
    info!("Converting match {match_id} to a tournament round");
    let uid = require_uid(dao, &jwt_data).await?;

    let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
        return Ok(ConvertMatchToTournamentResponse::NotFound(PlainText(
            "match not found".into(),
        )));
    };
    if !matches!(
        caller_match_authority_role(&agg.match_, &uid),
        Some(dao::records::MatchPlayerRole::Owner | dao::records::MatchPlayerRole::Admin)
    ) {
        return Ok(ConvertMatchToTournamentResponse::Forbidden(PlainText(
            "only a match owner or admin can convert it to a tournament".into(),
        )));
    }
    if agg.match_.status != "in_progress" {
        return Ok(ConvertMatchToTournamentResponse::ValidationError(
            PlainText("only a match that's in progress can be converted to a tournament".into()),
        ));
    }

    // A match already in a tournament can only continue a rotating one.
    let existing_tournament = match &agg.match_.tournament_id {
        Some(tournament_id) => {
            let tournament = dao
                .get_tournament(tournament_id)
                .await
                .map_err(dao_internal)?;
            match tournament {
                Some(t)
                    if t.format == dao::records::TournamentFormatRecord::Rotating
                        && t.status == "in_progress" =>
                {
                    Some(t)
                }
                _ => {
                    return Ok(ConvertMatchToTournamentResponse::ValidationError(
                        PlainText(
                            "this match is part of a tournament that can't take another round"
                                .into(),
                        ),
                    ));
                }
            }
        }
        None => None,
    };

    let side_ids: std::collections::HashSet<&str> =
        agg.sides.iter().map(|s| s.side_id.as_str()).collect();
    for a in &input.side_assignments {
        if !agg.players.iter().any(|p| p.player_id == a.player_id) {
            return Ok(ConvertMatchToTournamentResponse::ValidationError(
                PlainText(format!("player `{}` is not on this match", a.player_id)),
            ));
        }
        if let Some(side_id) = &a.side_id
            && !side_ids.contains(side_id.as_str())
        {
            return Ok(ConvertMatchToTournamentResponse::ValidationError(
                PlainText(format!("side `{side_id}` is not part of this match")),
            ));
        }
    }

    // The round's result: the caller's, or what live scoring adds up to.
    let (score_record, winner_side_id) = match &input.score {
        Some(score) => {
            if score_side_ids(score)
                .iter()
                .any(|sid| !side_ids.contains(sid))
            {
                return Ok(ConvertMatchToTournamentResponse::ValidationError(
                    PlainText("score references a side that is not part of this match".into()),
                ));
            }
            let ids: Vec<String> = agg.sides.iter().map(|s| s.side_id.clone()).collect();
            (
                score_to_record(score),
                submitted_winner(score, &ids, input.winner_side_id.clone()),
            )
        }
        None => {
            let live = if is_live_scored_sport(&agg.match_.match_type) {
                dao.get_match_score(&match_id, &agg.match_.match_type)
                    .await
                    .map_err(dao_internal)?
            } else {
                None
            };
            let Some(record) = live else {
                return Ok(ConvertMatchToTournamentResponse::ValidationError(
                    PlainText(
                        "this match has no score yet, so it can't be ended as a round".into(),
                    ),
                ));
            };
            let derived = match_score_from_record(&record);
            let ids: Vec<String> = agg.sides.iter().map(|s| s.side_id.clone()).collect();
            let winner = submitted_winner(&derived, &ids, input.winner_side_id.clone());
            (score_to_record(&derived), winner)
        }
    };

    let now = now_iso();

    let tournament = match existing_tournament {
        Some(t) => t,
        None => rotating_tournament_record(&agg.match_, &uid, "in_progress", &now)?,
    };

    // The next round: a copy of this match with a fresh result, its own
    // sides and the same joined players, some of them on new sides.
    let new_match_id = new_id();
    let copy = agg.duplicate(new_match_id.clone(), now.clone(), now.clone());
    let mut next = copy.match_;
    next.status = "in_progress".to_string();

    let reassigned: HashMap<&str, &Option<String>> = input
        .side_assignments
        .iter()
        .map(|a| (a.player_id.as_str(), &a.side_id))
        .collect();
    let next_players: Vec<dao::records::MatchPlayerRecord> = copy
        .players
        .into_iter()
        .map(|mut player| {
            if let Some(side_id) = reassigned.get(player.player_id.as_str()) {
                player.side_id = side_id
                    .as_ref()
                    .and_then(|id| copy.side_ids.get(id).cloned());
            }
            player
        })
        .collect();

    let conversion = dao::tournament_ops::RoundConversion {
        source: &agg.match_,
        score: dao::records::ConfirmedScoreRecord {
            score: score_record,
            winner_side_id,
        },
        added_by: &uid,
    };
    match dao
        .create_rotating_round(tournament, &mut next, &next_players, Some(conversion))
        .await
    {
        Ok(()) => {}
        Err(dao::DaoError::Conflict(msg)) => {
            return Ok(ConvertMatchToTournamentResponse::Conflict(PlainText(msg)));
        }
        Err(e) => return Err(dao_internal(e)),
    }

    let tournaments = tournaments_for_matches(dao, [&next]).await?;
    let mut sides: Vec<dao::records::MatchSideRecord> = next.sides.values().cloned().collect();
    sides.sort_by(|a, b| a.side_id.cmp(&b.side_id));
    let mut m = match_from_records(&next, &sides, &next_players, false, &tournaments);
    m.viewer_role = caller_match_authority_role(&next, &uid).map(match_player_role_from_record);
    sign_match_headers(assets, &mut m);
    let m = hydrate_match(dao, m).await?;
    Ok(ConvertMatchToTournamentResponse::Match(Json(m)))
}

/// A rotating tournament named after `m`, organised by its owner and admins.
fn rotating_tournament_record(
    m: &dao::records::MatchRecord,
    uid: &str,
    status: &str,
    now: &str,
) -> Result<dao::records::TournamentRecord> {
    let mut authority = m.authority.clone();
    authority
        .entry(m.created_by_user_id.clone())
        .or_insert(dao::records::MatchPlayerRole::Owner);
    let starts_at = chrono::DateTime::parse_from_rfc3339(&m.starts_at)
        .map_err(|e| Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR))?;
    Ok(dao::records::TournamentRecord {
        id: new_id(),
        created_by_user_id: uid.into(),
        name: m.name.clone(),
        description: m.description.clone(),
        match_type: m.match_type.clone(),
        format: dao::records::TournamentFormatRecord::Rotating,
        match_format: m.format.clone(),
        status: status.to_string(),
        entry_audience: dao::records::TournamentEntryAudienceRecord::Players,
        team_formation: None,
        squad_size: m.sides.iter().filter_map(|side| side.1.max_players).max(),
        min_teams: 2,
        max_teams: None,
        location: m.location.clone(),
        frequency: "weekly".to_string(),
        weekday: chrono::Datelike::weekday(&starts_at).num_days_from_sunday() as u8,
        first_round_starts_at: m.starts_at.clone(),
        timezone: "UTC".to_string(),
        points_win: 1,
        points_draw: 0,
        points_loss: 0,
        seeding: dao::records::TournamentSeedingRecord::Random,
        generation: dao::records::TournamentGenerationRecord::Manual,
        next_round: 0,
        entry_count: 0,
        authority,
        squad_labels: std::collections::HashMap::new(),
        open_join: None,
        created_at: now.into(),
    })
}

#[derive(ApiResponse)]
pub(super) enum ConvertScheduledMatchResponse {
    /// The new tournament, open and with no rounds.
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// Only a match's owner or an admin can convert it.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The match changed or its roster is too large to convert.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

pub(super) async fn convert_scheduled_match_to_tournament(
    dao: &dao::Dao,
    jwt_data: JwtClaims,
    match_id: String,
) -> Result<ConvertScheduledMatchResponse> {
    info!("Converting scheduled match {match_id} to an open tournament");
    let uid = require_uid(dao, &jwt_data).await?;

    let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
        return Ok(ConvertScheduledMatchResponse::NotFound(PlainText(
            "match not found".into(),
        )));
    };
    if !matches!(
        caller_match_authority_role(&agg.match_, &uid),
        Some(dao::records::MatchPlayerRole::Owner | dao::records::MatchPlayerRole::Admin)
    ) {
        return Ok(ConvertScheduledMatchResponse::Forbidden(PlainText(
            "only a match owner or admin can convert it to a tournament".into(),
        )));
    }
    let refuse = |msg: &str| {
        Ok(ConvertScheduledMatchResponse::ValidationError(PlainText(
            msg.into(),
        )))
    };
    if agg.match_.status != "scheduled" {
        return refuse("only a match that hasn't started can be converted to an open tournament");
    }
    if agg.match_.tournament_id.is_some() {
        return refuse("this match is already part of a tournament");
    }
    if agg.match_.series_id.is_some() {
        return refuse("a match in a series can't be converted before it starts");
    }

    let now = now_iso();
    let tournament = rotating_tournament_record(&agg.match_, &uid, "open", &now)?;
    match dao
        .create_open_rotating_tournament_from_match(
            tournament.clone(),
            &agg.match_,
            &agg.players,
            &uid,
        )
        .await
    {
        Ok(()) => {}
        Err(dao::DaoError::Conflict(msg)) => {
            return Ok(ConvertScheduledMatchResponse::Conflict(PlainText(msg)));
        }
        Err(e) => return Err(dao_internal(e)),
    }
    let mut tournament = tournament;
    tournament.entry_count = agg.players.iter().filter(|p| p.has_joined()).count() as u64;
    Ok(ConvertScheduledMatchResponse::Tournament(Json(
        tournament_from_record(&tournament),
    )))
}
