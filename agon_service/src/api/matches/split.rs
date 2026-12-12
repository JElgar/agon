use crate::access::require_uid;
use crate::assets::Assets;
use crate::auth::JwtClaims;
use crate::hydrate::{hydrate_match, tournaments_for_matches};
use crate::mapping::{
    dao_internal, is_live_scored_sport, match_from_records, match_player_role_from_record,
    match_score_from_record, score_side_ids, score_to_record,
};
use crate::match_rules::submitted_winner;
use crate::media::sign_match_headers;
use crate::models::{Match, SplitMatchInput};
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
pub(super) enum SplitMatchResponse {
    /// The next round's match.
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// Only a match's owner or an admin can split it.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The match stopped being in progress before the split went through.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

pub(super) async fn split_match(
    dao: &dao::Dao,
    assets: &Assets,
    jwt_data: JwtClaims,
    match_id: String,
    input: SplitMatchInput,
) -> Result<SplitMatchResponse> {
    info!("Splitting match {match_id} into a new round");
    let uid = require_uid(dao, &jwt_data).await?;

    let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
        return Ok(SplitMatchResponse::NotFound(PlainText(
            "match not found".into(),
        )));
    };
    if !matches!(
        caller_match_authority_role(&agg.match_, &uid),
        Some(dao::records::MatchPlayerRole::Owner | dao::records::MatchPlayerRole::Admin)
    ) {
        return Ok(SplitMatchResponse::Forbidden(PlainText(
            "only a match owner or admin can split it into a new round".into(),
        )));
    }
    if agg.match_.status != "in_progress" {
        return Ok(SplitMatchResponse::ValidationError(PlainText(
            "only a match that's in progress can be split into a new round".into(),
        )));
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
                    return Ok(SplitMatchResponse::ValidationError(PlainText(
                        "this match is part of a tournament that can't take another round".into(),
                    )));
                }
            }
        }
        None => None,
    };

    let side_ids: std::collections::HashSet<&str> =
        agg.sides.iter().map(|s| s.side_id.as_str()).collect();
    for a in &input.side_assignments {
        if !agg.players.iter().any(|p| p.player_id == a.player_id) {
            return Ok(SplitMatchResponse::ValidationError(PlainText(format!(
                "player `{}` is not on this match",
                a.player_id
            ))));
        }
        if let Some(side_id) = &a.side_id
            && !side_ids.contains(side_id.as_str())
        {
            return Ok(SplitMatchResponse::ValidationError(PlainText(format!(
                "side `{side_id}` is not part of this match"
            ))));
        }
    }

    // The round's result: the caller's, or what live scoring adds up to.
    let (score_record, winner_side_id) = match &input.score {
        Some(score) => {
            if score_side_ids(score)
                .iter()
                .any(|sid| !side_ids.contains(sid))
            {
                return Ok(SplitMatchResponse::ValidationError(PlainText(
                    "score references a side that is not part of this match".into(),
                )));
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
                return Ok(SplitMatchResponse::ValidationError(PlainText(
                    "this match has no score yet, so it can't be ended as a round".into(),
                )));
            };
            let derived = match_score_from_record(&record);
            let ids: Vec<String> = agg.sides.iter().map(|s| s.side_id.clone()).collect();
            let winner = submitted_winner(&derived, &ids, input.winner_side_id.clone());
            (score_to_record(&derived), winner)
        }
    };

    let now = now_iso();

    // The tournament this round belongs to, and the next round's number.
    let (tournament_id, new_round, created_tournament) = match &existing_tournament {
        Some(t) => {
            let mut max_round = 0;
            let mut cursor: Option<String> = None;
            loop {
                let page = dao
                    .list_tournament_matches(&t.id, cursor.as_deref(), 50)
                    .await
                    .map_err(dao_internal)?;
                for m in &page.items {
                    if let Some(r) = m.tournament_round {
                        max_round = max_round.max(r.round);
                    }
                }
                match page.next_cursor {
                    Some(c) => cursor = Some(c),
                    None => break,
                }
            }
            (t.id.clone(), max_round + 1, None)
        }
        None => {
            let mut authority = agg.match_.authority.clone();
            authority
                .entry(agg.match_.created_by_user_id.clone())
                .or_insert(dao::records::MatchPlayerRole::Owner);
            let starts_at =
                chrono::DateTime::parse_from_rfc3339(&agg.match_.starts_at).map_err(|e| {
                    Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR)
                })?;
            let tournament = dao::records::TournamentRecord {
                id: new_id(),
                created_by_user_id: uid.clone(),
                name: agg.match_.name.clone(),
                description: agg.match_.description.clone(),
                match_type: agg.match_.match_type.clone(),
                format: dao::records::TournamentFormatRecord::Rotating,
                match_format: agg.match_.format.clone(),
                status: "in_progress".to_string(),
                entry_audience: dao::records::TournamentEntryAudienceRecord::Players,
                team_formation: None,
                squad_size: None,
                min_teams: 2,
                max_teams: None,
                location: agg.match_.location.clone(),
                frequency: "weekly".to_string(),
                weekday: chrono::Datelike::weekday(&starts_at).num_days_from_sunday() as u8,
                first_round_starts_at: agg.match_.starts_at.clone(),
                timezone: "UTC".to_string(),
                points_win: 1,
                points_draw: 0,
                points_loss: 0,
                seeding: dao::records::TournamentSeedingRecord::Random,
                generation: dao::records::TournamentGenerationRecord::Manual,
                entry_count: 0,
                authority,
                squad_labels: std::collections::HashMap::new(),
                created_at: now.clone(),
            };
            match dao.create_tournament(&tournament).await {
                Ok(()) => {}
                Err(dao::DaoError::Conflict(msg)) => {
                    return Ok(SplitMatchResponse::ValidationError(PlainText(msg)));
                }
                Err(e) => return Err(dao_internal(e)),
            }
            (tournament.id.clone(), 1, Some(tournament))
        }
    };

    // The next round: same match, fresh result, sides re-minted so its
    // scores and rosters never touch this round's.
    let side_id_map: HashMap<String, String> = agg
        .sides
        .iter()
        .map(|s| (s.side_id.clone(), new_id()))
        .collect();
    let new_match_id = new_id();
    let mut next = agg.match_.clone();
    next.id = new_match_id.clone();
    next.status = "in_progress".to_string();
    next.starts_at = now.clone();
    next.created_at = now.clone();
    next.series_id = None;
    next.tournament_id = Some(tournament_id.clone());
    next.tournament_round = Some(dao::records::TournamentRoundInfo {
        round: new_round,
        slot: 0,
    });
    next.confirmed_score = None;
    next.pending_score = None;
    next.like_count = 0;
    next.comment_count = 0;
    next.live_seq = 0;
    next.live_tip_seq = None;
    next.open_joined_count = 0;
    next.sides = agg
        .sides
        .iter()
        .map(|s| {
            let mut side = s.clone();
            side.side_id = side_id_map[&s.side_id].clone();
            side.open_joined_count = 0;
            (side.side_id.clone(), side)
        })
        .collect();
    next.side_authority = agg
        .match_
        .side_authority
        .iter()
        .filter_map(|(side_id, admins)| Some((side_id_map.get(side_id)?.clone(), admins.clone())))
        .collect();

    let reassigned: HashMap<&str, &Option<String>> = input
        .side_assignments
        .iter()
        .map(|a| (a.player_id.as_str(), &a.side_id))
        .collect();
    let next_players: Vec<dao::records::MatchPlayerRecord> = agg
        .players
        .iter()
        .filter(|p| p.invitation.is_none())
        .map(|p| {
            let side_id = match reassigned.get(p.player_id.as_str()) {
                Some(side_id) => (*side_id).clone(),
                None => p.side_id.clone(),
            };
            let mut player = p.clone();
            player.player_id = new_id();
            player.side_id = side_id.and_then(|id| side_id_map.get(&id).cloned());
            player
        })
        .collect();

    match dao.create_match(&next, &next_players).await {
        Ok(()) => {}
        Err(dao::DaoError::Conflict(msg)) => {
            return Ok(SplitMatchResponse::ValidationError(PlainText(msg)));
        }
        Err(e) => return Err(dao_internal(e)),
    }

    // Only now end this round: if anything above failed, the match is
    // still running and the split can simply be tried again.
    match dao
        .end_match_as_tournament_round(
            &match_id,
            dao::records::ConfirmedScoreRecord {
                score: score_record,
                winner_side_id,
            },
            created_tournament.as_ref().map(|t| (t.id.as_str(), 0)),
        )
        .await
    {
        Ok(()) => {}
        Err(dao::DaoError::Conflict(msg)) => {
            return Ok(SplitMatchResponse::Conflict(PlainText(msg)));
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
    Ok(SplitMatchResponse::Match(Json(m)))
}
