use crate::access::require_uid;
use crate::api::team_invites::new_team_invite;
use crate::assets::Assets;
use crate::auth::JwtClaims;
use crate::hydrate::{hydrate_match, tournaments_for_matches};
use crate::invites::build_invited_player;
use crate::mapping::{
    dao_internal, has_roster_identity, location_to_record, match_format_sport_tag,
    match_format_to_record, match_from_records, match_player_role_from_record, match_type_tag,
    ranked_guest_invites_reason, resolve_score_ids, score_to_record, unrankable_sport_reason,
    unratable_players,
};
use crate::match_rules::{
    MAX_SCHEDULED_START_IN_PAST, submitted_winner, tournament_team_side_refusal,
};
use crate::media::{resolve_asset_urls, sign_match_headers};
use crate::models::{CreateMatchInput, CreateMatchSideInput, Match};
use crate::permissions::{
    caller_can_manage_team, caller_is_tournament_admin, caller_match_authority_role,
};
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::Result;

use poem_openapi::ApiResponse;
use poem_openapi::payload::{Json, PlainText};
use tracing::info;

/// The colour of a side waiting on an invited team that has no colour of its
/// own and wasn't given one.
const INVITED_TEAM_SIDE_COLOUR: &str = "#64748B";

#[derive(ApiResponse)]
pub(super) enum CreateMatchResponse {
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

pub(super) async fn create_match(
    dao: &dao::Dao,
    assets: &Assets,
    jwt_data: JwtClaims,
    mut input: CreateMatchInput,
) -> Result<CreateMatchResponse> {
    info!("Creating match {}", input.name);
    let uid = require_uid(dao, &jwt_data).await?;

    // Adding this match to an existing tournament (manual-generation
    // league only — see `CreateMatchInput::tournament_id`'s doc
    // comment). Resolves each side's `team_id`/`tournament_squad`
    // against the tournament's accepted entrants up front, so every
    // ordinary validation below (name/colour/team_shared, roster
    // checks, …) runs against the same fully-resolved `input.sides` an
    // ordinary ad-hoc match would have.
    //
    // `squad_side_client_ids` remembers which sides were resolved from
    // a `tournament_squad`, so the squad's accepted-entry members can
    // be added as already-in players below, the same shape
    // `start_tournament`'s teamless generation uses.
    let mut squad_side_client_ids: std::collections::HashMap<String, u32> = Default::default();
    // Populated only inside the `Players`-audience branch below; read
    // afterwards to seed each squad side's roster with its accepted
    // entrants (see the player-building section further down).
    let mut tournament_squad_members: std::collections::HashMap<u32, Vec<String>> =
        Default::default();
    // Set when the match is a round of a rotating tournament.
    let mut rotating_round: Option<u32> = None;
    if let Some(tournament_id) = input.tournament_id.clone() {
        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(CreateMatchResponse::ValidationError(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(CreateMatchResponse::ValidationError(PlainText(
                "only the tournament's owner or an admin can add a match to it".into(),
            )));
        }
        if tournament.status != "in_progress" {
            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                "tournament is `{}`, not `in_progress`",
                tournament.status
            ))));
        }
        let rotating = tournament.format == dao::records::TournamentFormatRecord::Rotating;
        if rotating {
            // A round of a rotating tournament is an ordinary match with
            // ad-hoc sides: there are no entrants or squads to pick from.
            if input
                .sides
                .iter()
                .any(|s| s.team_id.is_some() || s.tournament_squad.is_some())
            {
                return Ok(CreateMatchResponse::ValidationError(PlainText(
                    "a round of a rotating tournament has ad-hoc sides, with no team or squad"
                        .into(),
                )));
            }
            if match_type_tag(&input.match_type) != tournament.match_type {
                return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                    "tournament is for `{}`, not `{}`",
                    tournament.match_type,
                    match_type_tag(&input.match_type)
                ))));
            }
            rotating_round = Some(
                dao.next_tournament_round(&tournament_id)
                    .await
                    .map_err(dao_internal)?,
            );
        } else if tournament.format != dao::records::TournamentFormatRecord::League
            || tournament.generation != dao::records::TournamentGenerationRecord::Manual
        {
            return Ok(CreateMatchResponse::ValidationError(PlainText(
                "matches can only be added one at a time to a manual-generation league tournament"
                    .into(),
            )));
        }

        if !rotating {
            // Accepted entries, bucketed by squad for a teamless
            // tournament — same source `start_tournament` reads, just on
            // demand rather than once at `start`.
            let mut accepted_entrant_ids: std::collections::HashSet<String> = Default::default();
            let mut cursor: Option<String> = None;
            loop {
                let page = dao
                    .list_tournament_entries(&tournament_id, cursor.as_deref(), 50)
                    .await
                    .map_err(dao_internal)?;
                for e in page.items {
                    if e.status != "accepted" {
                        continue;
                    }
                    accepted_entrant_ids.insert(e.entrant_id.clone());
                    if let Some(squad) = e.squad {
                        tournament_squad_members
                            .entry(squad)
                            .or_default()
                            .push(e.entrant_id);
                    }
                }
                match page.next_cursor {
                    Some(c) => cursor = Some(c),
                    None => break,
                }
            }

            let mut resolved_sides = Vec::with_capacity(input.sides.len());
            for side in input.sides.into_iter() {
                match tournament.entry_audience {
                    dao::records::TournamentEntryAudienceRecord::Teams => {
                        if side.tournament_squad.is_some() {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(
                                "tournament_squad only applies to a teamless tournament".into(),
                            )));
                        }
                        let Some(team_id) = &side.team_id else {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                                "side `{}` needs a team_id — this tournament's entrants are teams",
                                side.client_id
                            ))));
                        };
                        if !accepted_entrant_ids.contains(team_id) {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                                "`{team_id}` is not an accepted entrant of this tournament"
                            ))));
                        }
                        resolved_sides.push(side);
                    }
                    dao::records::TournamentEntryAudienceRecord::Players => {
                        if side.team_id.is_some() {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                                "side `{}` needs tournament_squad, not team_id — this tournament's entrants are players",
                                side.client_id
                            ))));
                        }
                        let Some(squad) = side.tournament_squad else {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                                "side `{}` needs tournament_squad — this tournament's entrants are players",
                                side.client_id
                            ))));
                        };
                        if !tournament_squad_members.contains_key(&squad) {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                                "no accepted entrants are assigned to squad {squad}"
                            ))));
                        }
                        // The squad's tournament team, created when the
                        // tournament started. The side shows the team's name
                        // and colour, so nothing is copied onto it.
                        squad_side_client_ids.insert(side.client_id.clone(), squad);
                        resolved_sides.push(CreateMatchSideInput {
                            client_id: side.client_id,
                            team_id: Some(dao::records::squad_team_id(&tournament_id, squad)),
                            name: None,
                            colour: None,
                            max_players: side.max_players,
                            team_join_enabled: Some(false),
                            tournament_squad: None,
                        });
                    }
                }
            }
            input.sides = resolved_sides;
        }
    } else if let Some(msg) =
        tournament_team_side_refusal(dao, input.sides.iter().filter_map(|s| s.team_id.clone()))
            .await?
    {
        // Outside a tournament, no side may be a tournament's squad team.
        return Ok(CreateMatchResponse::ValidationError(PlainText(msg)));
    }

    // Outside a tournament, a team the creator doesn't own or admin isn't
    // linked straight away: the side starts as an ad-hoc one named after the
    // team, and the team's admins get an invite to take it.
    let mut invited_teams: std::collections::HashMap<String, dao::records::TeamRecord> =
        Default::default();
    if input.tournament_id.is_none() {
        let team_ids: std::collections::BTreeSet<String> = input
            .sides
            .iter()
            .filter_map(|s| s.team_id.clone())
            .collect();
        for team_id in team_ids {
            let Some(team) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
                return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                    "team `{team_id}` not found"
                ))));
            };
            if !caller_can_manage_team(&team, &uid) {
                invited_teams.insert(team_id, team.team);
            }
        }
    }

    // Resolve any header images to asset id + stored URL (must be
    // uploaded, owned by the caller, and of `match_header` purpose).
    let header_asset_ids = input.header_photo_asset_ids.clone().unwrap_or_default();
    let header_photos =
        match resolve_asset_urls(dao, &uid, "match_header", &header_asset_ids).await? {
            Ok(resolved) => resolved
                .into_iter()
                .map(|(asset_id, url)| dao::records::HeaderPhotoRecord { asset_id, url })
                .collect::<Vec<_>>(),
            Err(msg) => return Ok(CreateMatchResponse::ValidationError(PlainText(msg))),
        };

    // A match needs at least two sides for a score to be meaningful.
    if input.sides.len() < 2 {
        return Ok(CreateMatchResponse::ValidationError(PlainText(
            "a match must have at least two sides".to_string(),
        )));
    }

    // A side's name normally comes from its team, so a client-supplied
    // name alongside a `team_id` is redundant — except when two sides
    // share the *same* team (e.g. an intra-squad practice match), where
    // the team name alone can't tell the sides apart and a name is the
    // only way to distinguish them.
    for side in &input.sides {
        if side.team_id.is_none()
            || side.name.is_none()
            || squad_side_client_ids.contains_key(&side.client_id)
        {
            continue;
        }
        let team_shared = input
            .sides
            .iter()
            .any(|other| other.client_id != side.client_id && other.team_id == side.team_id);
        if !team_shared {
            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                "side `{}` can't have both a name and a team unless another side shares that team",
                side.client_id
            ))));
        }
    }

    // An ad-hoc side (no team) needs a name unless it's capped small
    // enough to be identified by its players instead (1v1 or 2v2, see
    // `has_roster_identity`). This keys off the cap rather than the
    // sport, so the UI decides what a format means (singles sets 1,
    // doubles 2) and a bigger racket side or a 2-a-side football game
    // follow the same rule.
    for side in &input.sides {
        let has_name = side
            .name
            .as_deref()
            .map(str::trim)
            .is_some_and(|n| !n.is_empty());
        if side.team_id.is_none() && !has_name && !has_roster_identity(side.max_players) {
            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                "side `{}` needs a name unless it has a team or a max_players of 2 or less",
                side.client_id
            ))));
        }
    }

    // Colour is only for an ad-hoc side: a linked team is normally the
    // source of truth for colour instead — except the same derby
    // exception as name, since two sides sharing one team need a colour
    // each to be told apart the same way they need a name each. An
    // ad-hoc side always needs one, having no team to fall back on.
    for side in &input.sides {
        if side.colour.is_none() && side.team_id.is_none() {
            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                "side `{}` needs a colour when it has no team",
                side.client_id
            ))));
        }
        if side.colour.is_some()
            && side.team_id.is_some()
            && !squad_side_client_ids.contains_key(&side.client_id)
        {
            let team_shared = input
                .sides
                .iter()
                .any(|other| other.client_id != side.client_id && other.team_id == side.team_id);
            if !team_shared {
                return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                    "side `{}` can't have both a colour and a team unless another side shares that team",
                    side.client_id
                ))));
            }
        }
    }

    // A supplied format must be for this match's own sport — a football
    // match can't carry cricket's overs-per-innings setting, say.
    if let Some(fmt) = &input.format {
        let tag = match_format_sport_tag(fmt);
        if tag != match_type_tag(&input.match_type) {
            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                "format is for `{tag}` but match is `{}`",
                match_type_tag(&input.match_type)
            ))));
        }
    }

    // Ranked needs a ladder to rate into, and a sport without one
    // (`other`, deliberately — see `rating::ladder_for`) would make a
    // ranked match nothing ever rates. There is no lock to check here, and
    // none to add: see `CreateMatchInput::ranked`.
    if input.ranked == Some(true)
        && let Some(reason) = unrankable_sport_reason(match_type_tag(&input.match_type))
    {
        return Ok(CreateMatchResponse::ValidationError(PlainText(reason)));
    }

    // A guest on a side makes a ranked match rate *nobody* — not them
    // (there is no profile to keep a rating on) and not anyone else
    // (Weng-Lin sums a side's beliefs, so rating around them would credit
    // their share of the result to their team-mates). The pipeline
    // refuses the whole match rather than rate part of it, which means
    // the organiser picks ranked, everyone plays, the score is agreed,
    // and nothing moves — with no response saying so, only a `warn` in
    // the worker. `update_match` has refused this for a while; creation
    // was the last way to reach a ranked match that can never be rated.
    //
    // Every external invited is judged, not only those given a side. An
    // unassigned guest is harmless to the gate as it stands, but someone
    // invited to a ranked match is meant to play in it, and the first
    // thing that puts them on a side makes the match unrateable — by
    // which point the result exists and this answer is far too late.
    // Creation is the only moment the choice is still free.
    if input.ranked == Some(true) {
        let guests = unratable_players(input.invites.iter().flat_map(|invite| {
            invite
                .invited_externals
                .iter()
                .map(|external| (None, Some(external.name.as_str())))
        }));
        if let Some(reason) = ranked_guest_invites_reason(&guests) {
            return Ok(CreateMatchResponse::ValidationError(PlainText(reason)));
        }
    }

    // The `starts_at` time must be consistent with whether a result is being
    // recorded: a match created with a score is already played (Completed),
    // so it must have started in the past; one without a score is upcoming
    // (Scheduled), so it must start in the future. This keeps the two create
    // modes ("scheduled" vs "complete") honest.
    let now_ts = chrono::Utc::now();
    if input.score.is_some() {
        if input.starts_at > now_ts {
            return Ok(CreateMatchResponse::ValidationError(PlainText(
                "a completed match's time must be in the past".to_string(),
            )));
        }
    } else if input.starts_at <= now_ts - MAX_SCHEDULED_START_IN_PAST {
        return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
            "a scheduled match's time can't be more than {} hours in the past",
            MAX_SCHEDULED_START_IN_PAST.num_hours()
        ))));
    }

    let now = now_iso();
    let match_id = new_id();

    // Assign a real side id per input side and remember the client_id -> id
    // mapping so invites and the score can be re-pointed at real ids.
    // Keyed by side_id (not a Vec) — sides are embedded on the match
    // record as a map, see `MatchRecord::sides`.
    let mut side_ids: std::collections::HashMap<String, String> = Default::default();
    let mut sides: std::collections::HashMap<String, dao::records::MatchSideRecord> =
        Default::default();
    let mut team_invites: Vec<dao::records::TeamInviteRecord> = Vec::new();
    for side in &input.sides {
        let side_id = new_id();
        side_ids.insert(side.client_id.clone(), side_id.clone());
        let invited = side
            .team_id
            .as_ref()
            .and_then(|team_id| invited_teams.get(team_id));
        let (team_id, invited_team_id, name, colour) = match invited {
            // Until the team accepts, the side carries the team's name and
            // colour itself (or the side's own, for a derby).
            Some(team) => {
                team_invites.push(new_team_invite(
                    team,
                    dao::records::TeamInviteTargetRecord::MatchSide {
                        match_id: match_id.clone(),
                        match_name: input.name.clone(),
                        side_id: side_id.clone(),
                    },
                    &uid,
                ));
                (
                    None,
                    Some(team.id.clone()),
                    Some(side.name.clone().unwrap_or_else(|| team.name.clone())),
                    Some(
                        side.colour
                            .clone()
                            .or_else(|| team.colour.clone())
                            .unwrap_or_else(|| INVITED_TEAM_SIDE_COLOUR.to_string()),
                    ),
                )
            }
            None => (
                side.team_id.clone(),
                None,
                side.name.clone(),
                side.colour.clone(),
            ),
        };
        sides.insert(
            side_id.clone(),
            dao::records::MatchSideRecord {
                side_id,
                invited_team_id,
                team_id,
                // Validated above: a name is only allowed here without a
                // team, or alongside a team shared with another side (to
                // tell the two apart) — never a lone team-assigned side.
                name,
                // Validated above: set exactly when there's no `team_id`.
                colour,
                max_players: side.max_players,
                team_join_enabled: side.team_join_enabled.unwrap_or(false) && invited.is_none(),
                // Ringers aren't configurable at creation — an organiser
                // opens a side to them afterwards, via the open-join
                // settings endpoint.
                open_join_enabled: false,
                open_join: None,
                max_open_spots: None,
                open_joined_count: 0,
                // `Dao::create_match` recomputes both from the players
                // list it's given, in the same transaction — placeholders.
                player_count: 0,
                roster_preview: Vec::new(),
            },
        );
    }

    // Build a player + invitation per invitee. Externals get a minted token
    // and a standalone invitation record; users get a user-kind invitation.
    // Also remember each invitee's "reference" (their own user id for a
    // real Agon user, or their caller-chosen `client_id` for a guest) ->
    // minted player id, so a create-time score's goal/card/batting detail
    // can be re-pointed at real player ids below, the same way side ids
    // already are.
    let mut player_records: Vec<dao::records::MatchPlayerRecord> = Vec::new();
    let mut invitation_records: Vec<dao::records::InvitationRecord> = Vec::new();
    let mut player_ids: std::collections::HashMap<String, String> = Default::default();

    // A teamless-tournament squad side's roster comes straight from its
    // accepted entrants, same shape as `start_tournament`'s teamless
    // generation (`invitation: None` — already in, no accept step).
    for (client_id, squad) in &squad_side_client_ids {
        let side_id = side_ids[client_id].clone();
        for user_id in tournament_squad_members.get(squad).into_iter().flatten() {
            player_records.push(dao::records::MatchPlayerRecord {
                player_id: new_id(),
                user_id: Some(user_id.clone()),
                display_name: None,
                side_id: Some(side_id.clone()),
                is_member_of_team: None,
                invitation: None,
                joined_via: None,
            });
        }
    }

    // If the creator opted to play, add them as an already-accepted player on
    // the chosen side — no invitation (they're the source of truth, not an
    // invitee, so there's no pending self-invite / notification to accept).
    // Remember their player id + side so a create-time score submission can be
    // attributed to them and their side pre-confirmed.
    let mut creator_player_id: Option<String> = None;
    let mut creator_side_id: Option<String> = None;
    // The creator always gets `Owner` in `authority`, whether or not
    // they play — see `MatchRecord::authority`'s doc comment.
    let authority =
        std::collections::HashMap::from([(uid.clone(), dao::records::MatchPlayerRole::Owner)]);
    if let Some(client_id) = &input.creator_side_client_id {
        let Some(side_id) = side_ids.get(client_id).cloned() else {
            return Ok(CreateMatchResponse::ValidationError(PlainText(
                "creator_side_client_id references an unknown side".into(),
            )));
        };
        let player_id = new_id();
        creator_player_id = Some(player_id.clone());
        creator_side_id = Some(side_id.clone());
        player_ids.insert(uid.clone(), player_id.clone());
        player_records.push(dao::records::MatchPlayerRecord {
            player_id,
            user_id: Some(uid.clone()),
            display_name: None,
            side_id: Some(side_id),
            is_member_of_team: None,
            invitation: None,
            joined_via: None,
        });
    }
    // Playing in your own match is `creator_side_client_id`, not an invite to
    // yourself: a self-invite would sit pending in the creator's own inbox and
    // never count them as a player.
    if input
        .invites
        .iter()
        .any(|invite| invite.invited_user_ids.contains(&uid))
    {
        return Ok(CreateMatchResponse::ValidationError(PlainText(
            "you can't invite yourself to a match; set creator_side_client_id to play in it".into(),
        )));
    }
    for invite in &input.invites {
        let side_id = invite
            .side_client_id
            .as_ref()
            .and_then(|c| side_ids.get(c).cloned());
        let reserve_spot = invite.reserve_spot.unwrap_or(false);
        for user_id in &invite.invited_user_ids {
            let (player, inv) = build_invited_player(
                &match_id,
                &input.name,
                &uid,
                side_id.clone(),
                Some(user_id.clone()),
                None,
                reserve_spot,
                &now,
            );
            player_ids.insert(user_id.clone(), player.player_id.clone());
            player_records.push(player);
            invitation_records.push(inv);
        }
        for external in &invite.invited_externals {
            let (player, inv) = build_invited_player(
                &match_id,
                &input.name,
                &uid,
                side_id.clone(),
                None,
                Some(external.name.clone()),
                reserve_spot,
                &now,
            );
            player_ids.insert(external.client_id.clone(), player.player_id.clone());
            player_records.push(player);
            invitation_records.push(inv);
        }
    }

    // A side with no players has no roster to fall back on for its display
    // name (see `MatchSide::name`'s chain: custom name -> team's name ->
    // a small side's players' names), so it needs a team or an explicit
    // name to be identifiable at all — e.g.
    // recording a result against an opposition you don't know the roster of.
    for side in &input.sides {
        let side_id = &side_ids[&side.client_id];
        let has_players = player_records
            .iter()
            .any(|p| p.side_id.as_deref() == Some(side_id.as_str()));
        if !has_players && side.team_id.is_none() && side.name.is_none() {
            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                "side `{}` has no players, so it needs a name or a team",
                side.client_id
            ))));
        }
        if let Some(max) = side.max_players {
            let count = player_records
                .iter()
                .filter(|p| p.side_id.as_deref() == Some(side_id.as_str()) && p.occupies_slot())
                .count() as u32;
            if count > max {
                return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                    "side `{}` has {count} players, over its max_players of {max}",
                    side.client_id
                ))));
            }
        }
    }

    // Resolve a create-time score's client-side ids to real side/player ids
    // (reject an unknown reference). This becomes a PENDING submission, not
    // a confirmed score: the reported result awaits the other side(s)'
    // confirmation via `POST /matches/:id/score-submissions/:sid/respond`
    // (mirrors the post-creation flow). The submitter's side is implicitly
    // confirmed.
    let (resolved_score, resolved_winner) = match &input.score {
        Some(score) => match resolve_score_ids(score, &side_ids, &player_ids) {
            Some(resolved) => (
                Some(score_to_record(&resolved)),
                submitted_winner(
                    &resolved,
                    &side_ids.values().cloned().collect::<Vec<_>>(),
                    input
                        .winner_side_id
                        .as_ref()
                        .and_then(|c| side_ids.get(c).cloned()),
                ),
            ),
            None => {
                return Ok(CreateMatchResponse::ValidationError(PlainText(
                    "score references an unknown side or player".into(),
                )));
            }
        },
        None => (None, None),
    };

    // A supplied score means the match was already played (Completed);
    // otherwise it is Scheduled. Confirmation is independent of status — a
    // Completed match may still carry an unconfirmed (pending) score.
    let status = if resolved_score.is_some() {
        "completed"
    } else {
        "scheduled"
    };

    // A create-time score becomes a PENDING submission attributed to the
    // creator, with the creator's side pre-confirmed (mirrors the respond
    // endpoint, which requires every side to confirm and treats the
    // submitter's side as implicitly confirmed). It only promotes to a
    // confirmed score once the other side(s) confirm. Submitting a score
    // therefore requires the creator to be a participant (someone must own
    // the submission); reject a score without `creator_side_client_id`.
    let (pending_score, pending_submission) = match resolved_score {
        Some(score_rec) => {
            let (Some(player_id), Some(side_id)) =
                (creator_player_id.clone(), creator_side_id.clone())
            else {
                return Ok(CreateMatchResponse::ValidationError(PlainText(
                    "a score can only be submitted by a participant; set \
                     creator_side_client_id to record the result"
                        .into(),
                )));
            };
            let submission_id = new_id();
            let confirmation = dao::records::ScoreConfirmationRecord {
                side_id: side_id.clone(),
                confirmed_by_player_id: player_id.clone(),
                confirmed_at: now.clone(),
            };
            let pending = dao::records::PendingScoreRecord {
                submission_id: submission_id.clone(),
                score: score_rec.clone(),
                winner_side_id: resolved_winner.clone(),
                confirmations: vec![confirmation],
            };
            let submission = dao::records::ScoreSubmissionRecord {
                submission_id,
                score: score_rec,
                winner_side_id: resolved_winner.clone(),
                status: String::from("pending"),
                submitted_by_player_id: player_id.clone(),
                submitted_at: now.clone(),
                // Seed the submitter's side as confirmed, so once the other
                // side responds "confirm" the submission is fully confirmed.
                responses: vec![dao::records::ScoreResponseRecord {
                    side_id,
                    responded_by_player_id: player_id,
                    response: String::from("confirm"),
                    responded_at: now.clone(),
                }],
            };
            (Some(pending), Some(submission))
        }
        None => (None, None),
    };

    let match_record = dao::records::MatchRecord {
        id: match_id.clone(),
        created_by_user_id: uid.clone(),
        name: input.name,
        description: input.description,
        match_type: match_type_tag(&input.match_type).to_string(),
        status: status.to_string(),
        starts_at: input
            .starts_at
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        allow_unassigned: input.allow_unassigned.unwrap_or(true),
        // Seeded here as a placeholder; `Dao::create_match` recomputes it
        // from `player_records` in the same transaction (mirrors how the
        // sides' own `player_count`/`roster_preview` above are handled).
        total_player_count: 0,
        location: input.location.as_ref().map(location_to_record),
        series_id: None,
        tournament_id: input.tournament_id.clone(),
        // A manually-added league match isn't part of a round/bracket
        // structure — see `CreateMatchInput::tournament_id`'s doc comment.
        // A rotating tournament's matches are numbered rounds.
        tournament_round: rotating_round
            .map(|round| dao::records::TournamentRoundInfo { round, slot: 0 }),
        header_photos,
        sides,
        confirmed_score: None,
        pending_score,
        like_count: 0,
        comment_count: 0,
        live_seq: 0,
        live_tip_seq: None,
        format: input.format.as_ref().map(match_format_to_record),
        // Friendly unless the organiser asked for ranked. Unconstrained on
        // purpose, even for an already-played match (a score and a past
        // `starts_at`) whose creator picks this knowing the result: there
        // is no earlier moment to have picked it at, and refusing to rate
        // after-the-fact results would refuse most amateur sport.
        // `CreateMatchInput::ranked` has the full argument, including the
        // gap confirmation doesn't close.
        ranked: input.ranked.unwrap_or(false),
        // A match created ranked never opens prompts: every player in a
        // spot at creation is the caller (who consents inline, above) or
        // an invitee, who is asked when they accept. Prompts exist only
        // for a *switch*, which finds players already in place.
        authority: authority.clone(),
        // No side-admin grants at creation — an organiser adds them
        // afterwards, via `PUT /matches/:match_id/sides/:side_id/admins`.
        side_authority: std::collections::HashMap::new(),
        // Not configurable at creation — an organiser opens a match to
        // the public afterwards, via the open-join settings endpoint.
        open_join: None,
        open_joined_count: 0,
        created_at: now.clone(),
    };

    // A creator who plays takes a spot like anyone else, so on a ranked
    // match they must be opted in, or consent now. A creator who only
    // organises takes no spot and is asked nothing, even if the box was
    // ticked: the consent is to *your own* rating.
    //
    // Nobody else on this roster needs checking. Every other player here
    // comes from `build_invited_player`, a pending invitation that takes no
    // spot, and the invitee consents on accepting it. That includes an
    // external's token invitation, since by the time anyone accepts it
    // they have an account. It's also why there is no "no externals on a
    // ranked match" check here: creation can only invite people, never add
    // them directly. (`update_match`'s `added_players` can, and is checked.)

    match dao.create_match(&match_record, &player_records).await {
        Ok(()) => {}
        Err(dao::DaoError::Conflict(msg)) => {
            return Ok(CreateMatchResponse::ValidationError(PlainText(msg)));
        }
        Err(e) => return Err(dao_internal(e)),
    }

    for invite in &team_invites {
        dao.create_team_invite(invite, false)
            .await
            .map_err(dao_internal)?;
    }

    // Persist the standalone invitation entities (best-effort; the match is
    // already created). These drive the invitee inbox / token acceptance.
    for inv in &invitation_records {
        dao.create_invitation(inv).await.map_err(dao_internal)?;
    }

    // Persist the create-time score submission (the pending score's history
    // record), so the other side can respond to it by id.
    if let Some(submission) = &pending_submission {
        dao.put_score_submission(&match_id, submission)
            .await
            .map_err(dao_internal)?;
    }

    // Stable order for the response (`hydrate_match` below re-resolves
    // each side's real name/roster_preview live from `player_records`
    // anyway — this only needs the right side_id/team_id/name per side).
    let mut sides_for_response: Vec<dao::records::MatchSideRecord> =
        match_record.sides.values().cloned().collect();
    sides_for_response.sort_by(|a, b| a.side_id.cmp(&b.side_id));

    let tournaments = tournaments_for_matches(dao, [&match_record]).await?;
    let mut m = match_from_records(
        &match_record,
        &sides_for_response,
        &player_records,
        false,
        &tournaments,
    );
    m.viewer_role =
        caller_match_authority_role(&match_record, &uid).map(match_player_role_from_record);
    sign_match_headers(assets, &mut m);
    let m = hydrate_match(dao, m).await?;
    Ok(CreateMatchResponse::Match(Json(m)))
}
