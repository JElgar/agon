use crate::access::{DeviceTouchCache, require_all, require_uid_scoped};
use crate::assets::Assets;
use crate::auth::JwtClaims;
use crate::hydrate::{hydrate_match, tournaments_for_matches};
use crate::mapping::{
    dao_internal, has_roster_identity, is_live_scored_sport, location_to_record,
    match_format_sport_tag, match_format_to_record, match_from_records,
    match_player_role_from_record, match_score_from_record, match_score_to_record,
    match_status_str, ranked_added_players_reason, ranked_lock_reason_for_update,
    rated_ranked_edit_reason, rating_ladder_for, score_side_ids, score_to_record,
    switch_to_ranked_reason, unrankable_sport_reason, unratable_players,
};
use crate::match_rules::{submitted_winner, update_match_input_is_scoring_only};
use crate::media::{resolve_asset_urls, sign_match_headers};
use crate::models::{Match, UpdateMatchInput};
use crate::permissions::{
    caller_is_match_admin, caller_match_authority_role, caller_side_admin_side_id,
};
use crate::util::{new_id, now_iso};
use agon_core::scope::Scope;
use agon_services_core::dao;
use poem::http::StatusCode;

use poem::{Error, Result};

use poem_openapi::ApiResponse;
use poem_openapi::payload::{Json, PlainText};
use tracing::info;

#[derive(ApiResponse)]
pub(crate) enum UpdateMatchResponse {
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller is not a participant in this match, so may not edit it.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The submitted `score` doesn't match what the server derives from the
    /// match's own persisted live detail. Refresh and resubmit, or set
    /// `override_live_score` to submit it anyway.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

pub(crate) async fn update_match(
    dao: &dao::Dao,
    assets: &Assets,
    device_touch: &DeviceTouchCache,
    jwt_data: JwtClaims,
    match_id: String,
    input: UpdateMatchInput,
) -> Result<UpdateMatchResponse> {
    info!("Updating match {match_id}");
    // A credential holding `matches:write` edits like its user. Any other
    // scoped credential (a paired watch, or an app approved for live scoring
    // only) may only finish a match (`status: completed`, scoring fields at
    // most); it can't edit anything else about it.
    let finish_only = jwt_data
        .granted_scopes()
        .is_some_and(|granted| !granted.contains(&Scope::MatchesWrite));
    let required_scope = if finish_only {
        Scope::LiveScoring
    } else {
        Scope::MatchesWrite
    };
    require_all(&jwt_data, &[required_scope])?;
    if finish_only
        && !(update_match_input_is_scoring_only(&input)
            && matches!(input.status, Some(crate::models::MatchStatus::Completed)))
    {
        return Ok(UpdateMatchResponse::Forbidden(PlainText(
            "this credential can only finish a match".into(),
        )));
    }
    let uid = require_uid_scoped(dao, device_touch, &jwt_data, required_scope).await?;

    // Load the current state (404 if missing).
    let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
        Some(a) => a,
        None => {
            return Ok(UpdateMatchResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        }
    };

    // Editing a match — details, format, roster, scores, or status (e.g.
    // cancelling it) — is a match-admin action. An ordinary player is
    // read-only on the match itself; `POST /matches/:match_id/leave` is
    // the one action left to them (see `caller_is_match_admin`'s doc
    // comment for exactly who qualifies as an admin here).
    //
    // A `SideAdmin` (authority over just one side, see
    // `MatchRecord::side_authority`) gets a narrower exception: they may
    // use this endpoint, but only to submit a score — never the rest of
    // this input, which stays match-admin-only.
    let caller_is_admin = caller_is_match_admin(dao, &agg, &uid).await?;
    let caller_side_admin_side = caller_side_admin_side_id(&agg.match_, &uid).map(str::to_string);
    if !caller_is_admin {
        match &caller_side_admin_side {
            Some(_) if update_match_input_is_scoring_only(&input) => {}
            _ => {
                return Ok(UpdateMatchResponse::Forbidden(PlainText(
                    "only a match admin can edit this match".into(),
                )));
            }
        }
    }

    // A lowered cap can't drop below the side's current roster — reject
    // rather than silently leaving it over-full.
    let side_join_settings: Vec<(String, Option<u32>, bool)> = match &input.side_join_settings {
        Some(updates) => {
            for u in updates {
                let Some(side) = agg.sides.iter().find(|s| s.side_id == u.side_id) else {
                    return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                        "side `{}` is not part of this match",
                        u.side_id
                    ))));
                };
                if let Some(max) = u.max_players
                    && side.player_count > max
                {
                    return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                        "side `{}` already has {} players, over the requested max_players of {max}",
                        u.side_id, side.player_count
                    ))));
                }
            }
            updates
                .iter()
                .map(|u| (u.side_id.clone(), u.max_players, u.team_join_enabled))
                .collect()
        }
        None => Vec::new(),
    };

    if let Some(fmt) = &input.format {
        // The format is locked once the match has left `scheduled`: it
        // can no longer be changed once scoring has started (live events
        // or a submitted score both move it to `in_progress`/`completed`)
        // or once the match is complete.
        if agg.match_.status != "scheduled" {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(
                "match format cannot be changed once scoring has started".into(),
            )));
        }

        // A supplied format must be for this match's own sport.
        let tag = match_format_sport_tag(fmt);
        if tag != agg.match_.match_type {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                "format is for `{tag}` but match is `{}`",
                agg.match_.match_type
            ))));
        }
    }

    // The state this request would leave the match in, needed by both the
    // ranked lock just below and the score validation further down —
    // computed once so the two can't disagree about what this PATCH does.
    let resulting_status = input
        .status
        .as_ref()
        .map(match_status_str)
        .unwrap_or(agg.match_.status.as_str());
    let resulting_starts_at = input
        .starts_at
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));

    // Only a genuine *change* of `ranked` is judged. Re-sending the flag
    // the match already has is a no-op, so a client PATCHing its whole
    // edit form keeps working once the match has been played.
    let ranked_change = input.ranked.filter(|r| *r != agg.match_.ranked);
    if ranked_change == Some(true)
        && let Some(reason) = unrankable_sport_reason(&agg.match_.match_type)
    {
        return Ok(UpdateMatchResponse::ValidationError(PlainText(reason)));
    }
    // Ranked/friendly locks once the result could be known — see
    // `ranked_lock_reason_for_update` for the rule, and for why it is
    // judged against the stored record *and* this request's resulting
    // state rather than either alone. Refused rather than ignored: a
    // caller who asked to put a played match on the ladder needs to be
    // told it didn't happen. Checked before anything below writes.
    if ranked_change.is_some()
        && let Some(reason) = ranked_lock_reason_for_update(
            &agg.match_,
            resulting_status,
            resulting_starts_at
                .as_deref()
                .unwrap_or(&agg.match_.starts_at),
            input.score.is_some(),
            chrono::Utc::now(),
        )
    {
        return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
            "a match can no longer be changed between ranked and friendly: {reason}"
        ))));
    }

    // A rated ranked match's inputs are closed: only its score can still
    // be corrected. See `rated_ranked_edit_reason` for why each of the
    // three is in the list, and why the score deliberately isn't.
    // Checked here, before anything below writes, because this handler's
    // writes aren't one transaction — a refusal after the first of them
    // would leave the roster half-edited.
    if let Some(reason) = rated_ranked_edit_reason(
        &agg.match_,
        input.added_players.as_ref().is_some_and(|p| !p.is_empty())
            || input
                .removed_player_ids
                .as_ref()
                .is_some_and(|p| !p.is_empty())
            || input
                .side_assignments
                .as_ref()
                .is_some_and(|p| !p.is_empty()),
        resulting_starts_at
            .as_deref()
            .is_some_and(|at| at != agg.match_.starts_at.as_str()),
        resulting_status != agg.match_.status.as_str(),
    ) {
        return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
            "{reason}: a rating can't be recomputed from a changed match, \
             so only the score can be corrected"
        ))));
    }

    // Everyone a ranked match rates, or could move in, is a linked account
    // opted in to its ladder. This request could break that in two ways,
    // and both are refused here, before anything below writes: adding
    // players directly to a match that is, or is about to be, ranked; and
    // switching a match to ranked with somebody in a spot, or waiting for
    // one, who can't be rated. Both put someone else in a ranked game, and
    // consent has to come from the player, so both refuse rather than ask.
    // Checked after the lock: on a match whose flag can't change anyway,
    // who is opted in is beside the point.
    //
    // The switch judges the roster as stored, so removing a player in the
    // same PATCH doesn't clear the way. That's deliberate. This handler's
    // writes aren't one transaction, and the flag (`update_match_meta`)
    // lands before the removals do, so a removal failing after it would
    // leave a ranked match with an unrateable player in a spot. Removing
    // them first costs one request. (Waitlist entries can't be removed by
    // this endpoint at all; `DELETE /matches/:match_id/waitlist/:user_id`
    // does that.)
    //
    // `added_players` is judged against the *resulting* `ranked`, so
    // switching and adding in one request is checked whole, while switching
    // to friendly and adding a ringer in one request is allowed.
    let resulting_ladder = rating_ladder_for(
        &agg.match_.match_type,
        input.ranked.unwrap_or(agg.match_.ranked),
    );
    let added_players = input.added_players.as_deref().unwrap_or_default();
    // A guest in a rotating tournament's round keeps their entry's id.
    for p in added_players.iter().filter(|p| p.player_id.is_some()) {
        let player_id = p.player_id.as_deref().unwrap_or_default();
        let guest_entry = match &agg.match_.tournament_id {
            Some(tournament_id) => dao
                .get_tournament_entry(tournament_id, player_id)
                .await
                .map_err(dao_internal)?
                .filter(|e| e.display_name.is_some()),
            None => None,
        };
        if p.user_id.is_some() || guest_entry.is_none() {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                "`{player_id}` is not a guest of this match's tournament"
            ))));
        }
    }
    // The ladder itself is no longer needed, only whether the match would
    // have one: the surviving rules say nothing about which sport it is.
    if resulting_ladder.is_some() && (ranked_change == Some(true) || !added_players.is_empty()) {
        // The players already in only need judging on a switch: a match
        // that was already ranked judged each of them on the way in.
        //
        // This used to read the waitlist and then batch-read every
        // profile involved, both for the opt-in rule. Nobody has to have
        // opted in for a match to rate now, so all that is left to check
        // is whether a player has an account — which their roster row
        // already says. The switch costs no extra read at all.
        let in_a_spot: Vec<&dao::records::MatchPlayerRecord> = if ranked_change == Some(true) {
            agg.players.iter().filter(|p| p.occupies_slot()).collect()
        } else {
            Vec::new()
        };

        let unratable_in_a_spot = unratable_players(
            in_a_spot
                .iter()
                .map(|p| (p.user_id.as_deref(), p.display_name.as_deref())),
        );
        if let Some(reason) = switch_to_ranked_reason(&unratable_in_a_spot) {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(reason)));
        }
        let unratable_added = unratable_players(
            added_players
                .iter()
                .map(|p| (p.user_id.as_deref(), p.display_name.as_deref())),
        );
        if let Some(reason) = ranked_added_players_reason(&unratable_added) {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(reason)));
        }
    }

    // Resolve any replacement header images to asset id + stored URL
    // (must be uploaded, owned by the caller, `match_header` purpose).
    // `None` = leave unchanged. The caller sends the *complete* desired
    // set each time (there's no append/remove-by-id on the server), so a
    // client that wants to keep existing photos re-sends their asset ids
    // (from `Match.header_photos[].asset_id`) alongside any new ones.
    let header_photos: Option<Vec<dao::records::HeaderPhotoRecord>> =
        match &input.header_photo_asset_ids {
            Some(ids) => match resolve_asset_urls(dao, &uid, "match_header", ids).await? {
                Ok(resolved) => Some(
                    resolved
                        .into_iter()
                        .map(|(asset_id, url)| dao::records::HeaderPhotoRecord { asset_id, url })
                        .collect(),
                ),
                Err(msg) => return Ok(UpdateMatchResponse::ValidationError(PlainText(msg))),
            },
            None => None,
        };

    // A cancelled match can't be scored.
    if resulting_status == "cancelled" && input.score.is_some() {
        return Ok(UpdateMatchResponse::ValidationError(PlainText(
            "a cancelled match cannot be scored".into(),
        )));
    }

    // Set of valid side ids on this match, to validate score references.
    let valid_sides: std::collections::HashSet<&str> =
        agg.sides.iter().map(|s| s.side_id.as_str()).collect();

    // Renaming a side: every referenced side must exist, and — mirroring
    // `create_match`'s validation — a side already linked to a team can
    // only get a custom name when another side shares that same team
    // (otherwise the team is the source of truth for the name).
    if let Some(renames) = &input.side_names {
        for rename in renames {
            let Some(side) = agg.sides.iter().find(|s| s.side_id == rename.side_id) else {
                return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                    "side `{}` is not part of this match",
                    rename.side_id
                ))));
            };
            if let (Some(team_id), Some(_)) = (&side.team_id, &rename.name) {
                let team_shared = agg.sides.iter().any(|other| {
                    other.side_id != side.side_id && other.team_id.as_deref() == Some(team_id)
                });
                if !team_shared {
                    return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                        "side `{}` can't have both a name and a team unless another side \
                         shares that team",
                        rename.side_id
                    ))));
                }
            }
        }
    }

    // Recolouring a side: every referenced side must exist. Setting a
    // colour alongside a team mirrors the rename rule above (only
    // allowed when another side shares that team); clearing a colour
    // (`colour: None`) is only valid when the side already has a team to
    // fall back on — mirrors `create_match`'s "needs a colour when it
    // has no team" rule, since clearing on a team-less side would leave
    // it without one.
    if let Some(colours) = &input.side_colours {
        for update in colours {
            let Some(side) = agg.sides.iter().find(|s| s.side_id == update.side_id) else {
                return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                    "side `{}` is not part of this match",
                    update.side_id
                ))));
            };
            match (&side.team_id, &update.colour) {
                (Some(team_id), Some(_)) => {
                    let team_shared = agg.sides.iter().any(|other| {
                        other.side_id != side.side_id
                            && other.team_id.as_deref() == Some(team_id.as_str())
                    });
                    if !team_shared {
                        return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                            "side `{}` can't have both a colour and a team unless another \
                             side shares that team",
                            update.side_id
                        ))));
                    }
                }
                (None, None) => {
                    return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                        "side `{}` needs a colour when it has no team",
                        update.side_id
                    ))));
                }
                _ => {}
            }
        }
    }

    // A side with no players (after this request's roster edits, if any)
    // needs a team or an explicit name to remain identifiable — same rule
    // `create_match` enforces up front. Only worth projecting when this
    // request can actually change a side's player count or name; an
    // unrelated edit (e.g. renaming the match) leaves existing sides alone.
    if input.added_players.is_some()
        || input.removed_player_ids.is_some()
        || input.side_assignments.is_some()
        || input.side_names.is_some()
    {
        // Project each existing player's resulting side_id: drop removed
        // ids, then apply this request's reassignments (unlisted players
        // keep their current side). `added_players` contribute their own
        // side_id straight away — they don't exist in `agg.players` yet.
        let removed: std::collections::HashSet<&str> = input
            .removed_player_ids
            .iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let reassigned: std::collections::HashMap<&str, &Option<String>> = input
            .side_assignments
            .iter()
            .flatten()
            .map(|a| (a.player_id.as_str(), &a.side_id))
            .collect();

        let mut final_side_ids: Vec<Option<String>> = agg
            .players
            .iter()
            .filter(|p| !removed.contains(p.player_id.as_str()))
            .map(|p| match reassigned.get(p.player_id.as_str()) {
                Some(side_id) => (*side_id).clone(),
                None => p.side_id.clone(),
            })
            .collect();
        final_side_ids.extend(
            input
                .added_players
                .iter()
                .flatten()
                .map(|p| p.side_id.clone()),
        );

        for side in &agg.sides {
            let has_players = final_side_ids
                .iter()
                .any(|sid| sid.as_deref() == Some(side.side_id.as_str()));
            if has_players {
                continue;
            }
            // A rename in this request wins over the side's existing
            // custom name (mirrors how the rename itself is applied).
            let effective_name = input
                .side_names
                .iter()
                .flatten()
                .find(|r| r.side_id == side.side_id)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| side.name.clone());
            if side.team_id.is_none() && effective_name.is_none() {
                return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                    "side `{}` would have no players, so it needs a name or a team",
                    side.side_id
                ))));
            }
        }
    }

    // `create_match`'s "an ad-hoc side needs a name unless it's capped at
    // 2" rule, applied to the side as it'll be after this request: a
    // rename and a cap change in the same request count together. Only
    // a change that breaks the rule is rejected, so an older unnamed,
    // uncapped side can still be edited (the UI resubmits every side's
    // settings on each save).
    for side in &agg.sides {
        if side.team_id.is_some() {
            continue;
        }
        let has_name = |name: Option<&str>| name.map(str::trim).is_some_and(|n| !n.is_empty());
        let name = match input
            .side_names
            .iter()
            .flatten()
            .find(|r| r.side_id == side.side_id)
        {
            Some(rename) => rename.name.as_deref(),
            None => side.name.as_deref(),
        };
        let max_players = match side_join_settings
            .iter()
            .find(|(id, _, _)| *id == side.side_id)
        {
            Some((_, max, _)) => *max,
            None => side.max_players,
        };
        let ok_before = has_name(side.name.as_deref()) || has_roster_identity(side.max_players);
        let ok_after = has_name(name) || has_roster_identity(max_players);
        if ok_before && !ok_after {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                "side `{}` needs a name unless it has a team or a max_players of 2 or less",
                side.side_id
            ))));
        }
    }

    // Completing a live-scored football/cricket/netball match still
    // requires an explicit `score` from the client (see
    // `LiveScoringPage`/`CricketLiveScoringPage`'s `finishMatch`, which
    // now builds one locally from the same persisted live detail before
    // sending it) — the server never fills one in silently. What it does
    // instead is cross-check: derive its own score from the match's
    // persisted live detail and, unless `override_live_score` says
    // otherwise, reject a client score that disagrees with it, so
    // confirmed results stay in sync with live scoring by default rather
    // than by convention.
    //
    // This check isn't limited to the PATCH that completes the match: it
    // fires for any submitted `score` as long as the match has live
    // detail recorded, whatever `status` this request carries (or
    // doesn't). A match still `in_progress` under live scoring can be
    // scored over by a plain "add/edit result" submission just as easily
    // as by one that explicitly completes it — that score differing from
    // the live detail is the same mistake either way (a separate score
    // quietly displacing the live-scored one instead of finishing it),
    // so it gets the same guard rather than only catching it at
    // completion time.
    if input.score.is_some()
        && is_live_scored_sport(&agg.match_.match_type)
        && let Some(record) = dao
            .get_match_score(&match_id, &agg.match_.match_type)
            .await
            .map_err(dao_internal)?
    {
        let derived_score = match_score_from_record(&record);

        if let Some(client_score) = &input.score
            && score_to_record(client_score) != score_to_record(&derived_score)
            && !input.override_live_score.unwrap_or(false)
        {
            return Ok(UpdateMatchResponse::Conflict(PlainText(
                "the submitted score doesn't match the match's live result — refresh \
                 and resubmit, or set override_live_score to submit it anyway"
                    .into(),
            )));
        }
    }
    // A scoped caller finishing a live-scored match has no score of its own to
    // send, so it gets the one the live detail adds up to. Any other caller
    // still has to supply one.
    let device_derived_score = if finish_only && input.score.is_none() {
        match dao
            .get_match_score(&match_id, &agg.match_.match_type)
            .await
            .map_err(dao_internal)?
        {
            Some(record) if is_live_scored_sport(&agg.match_.match_type) => {
                Some(match_score_from_record(&record))
            }
            _ => None,
        }
    } else {
        None
    };
    let effective_score = input.score.as_ref().or(device_derived_score.as_ref());

    // A match can't land on `completed` with no score at all — supplied,
    // or already recorded from an earlier submission (this PATCH might
    // just be re-asserting `completed`, or editing something unrelated,
    // on a match that already has one).
    if resulting_status == "completed"
        && effective_score.is_none()
        && agg.match_.confirmed_score.is_none()
        && agg.match_.pending_score.is_none()
    {
        return Ok(UpdateMatchResponse::ValidationError(PlainText(
            "a completed match needs a score".into(),
        )));
    }

    // A supplied score creates a new submission only when it differs from
    // the current confirmed score. For a not-yet-played match, a new score
    // also completes it.
    let mut status_override: Option<&str> = input.status.as_ref().map(match_status_str);

    // A score submitted here is a PENDING submission, not a confirmed one:
    // it awaits the other side(s)' confirmation via
    // `POST /matches/:id/score-submissions/:sid/respond`, exactly like a
    // create-time score (mirrors `create_match`/`respond_to_score_submission`).
    // This is what makes a resubmission after a dispute require fresh
    // approval instead of silently overriding the rejection.
    let mut pending_score: Option<dao::records::PendingScoreRecord> = None;
    // Set when a match admin who isn't an assigned participant submits the
    // score directly below — their authority over the match substitutes
    // for the per-side confirmation dance, so it lands as confirmed right
    // away instead of becoming a pending submission.
    let mut confirmed_score_override: Option<dao::records::ConfirmedScoreRecord> = None;
    let mut clear_pending_score = false;

    if let Some(score) = effective_score {
        // Validate every scored side exists on the match.
        let score_sides = score_side_ids(score);
        if score_sides.iter().any(|sid| !valid_sides.contains(sid)) {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(
                "score references a side that is not part of this match".into(),
            )));
        }

        let side_ids: Vec<_> = agg.sides.iter().map(|s| s.side_id.clone()).collect();
        let effective_winner_side_id =
            submitted_winner(score, &side_ids, input.winner_side_id.clone());
        let new_record = score_to_record(score);
        let differs = agg
            .match_
            .confirmed_score
            .as_ref()
            .map(|cs| cs.score != new_record || cs.winner_side_id != effective_winner_side_id)
            .unwrap_or(true);

        if differs {
            // The submission is attributed to the caller's own player/side
            // (needed so their side can be pre-confirmed, same as at
            // create time). A `SideAdmin` with no player row of their own
            // is attributed to the side their grant names instead (using
            // their user id in place of a player id — they need not be on
            // the roster at all). Only a caller with *no* side of their
            // own this way — a full match `Owner`/`Admin`, per the gate
            // above `update_match` — has their authority settle the
            // result outright instead of going through per-side
            // confirmation.
            let caller_player = agg
                .players
                .iter()
                .find(|p| p.user_id.as_deref() == Some(uid.as_str()));
            let caller_side = caller_player
                .and_then(|p| {
                    p.side_id
                        .as_ref()
                        .map(|sid| (p.player_id.clone(), sid.clone()))
                })
                .or_else(|| {
                    // Only a `SideAdmin`'s own side stands in for a
                    // player row here.
                    (!caller_is_admin)
                        .then(|| caller_side_admin_side.clone())
                        .flatten()
                        .map(|side_id| (uid.clone(), side_id))
                });

            // A full match `Owner`/`Admin` settles the result outright,
            // even when they are on a side themselves.
            let caller_side = if caller_is_admin { None } else { caller_side };
            match caller_side {
                Some((caller_player_id, caller_side_id)) => {
                    let submission_id = new_id();
                    let submitted_at = now_iso();
                    let confirmation = dao::records::ScoreConfirmationRecord {
                        side_id: caller_side_id.clone(),
                        confirmed_by_player_id: caller_player_id.clone(),
                        confirmed_at: submitted_at.clone(),
                    };
                    let pending = dao::records::PendingScoreRecord {
                        submission_id: submission_id.clone(),
                        score: new_record.clone(),
                        winner_side_id: effective_winner_side_id.clone(),
                        confirmations: vec![confirmation],
                    };
                    let submission = dao::records::ScoreSubmissionRecord {
                        submission_id,
                        score: new_record,
                        winner_side_id: effective_winner_side_id.clone(),
                        status: String::from("pending"),
                        submitted_by_player_id: caller_player_id.clone(),
                        submitted_at: submitted_at.clone(),
                        // Seed the submitter's side as confirmed, so once the other
                        // side(s) confirm, the submission becomes fully confirmed.
                        responses: vec![dao::records::ScoreResponseRecord {
                            side_id: caller_side_id,
                            responded_by_player_id: caller_player_id,
                            response: String::from("confirm"),
                            responded_at: submitted_at,
                        }],
                    };
                    dao.put_score_submission(&match_id, &submission)
                        .await
                        .map_err(dao_internal)?;

                    pending_score = Some(pending);
                }
                None => {
                    confirmed_score_override = Some(dao::records::ConfirmedScoreRecord {
                        score: new_record,
                        winner_side_id: effective_winner_side_id.clone(),
                    });
                    // Supersede any still-open submission from an
                    // earlier, undecided report now that an admin has
                    // settled the result directly.
                    clear_pending_score = true;
                }
            }

            // A not-yet-played match becomes Completed when first scored.
            if status_override.is_none() && agg.match_.status != "completed" {
                status_override = Some("completed");
            }
        }
    }

    // Persist a manually-supplied live-scoring record (a match entered
    // directly, without live scoring). For a live-scored match, there's
    // nothing to do here even at completion: `GET /matches/:id/score`
    // reads the same record live scoring has been keeping incrementally
    // up to date all along (see `append_live_events`), so completing the
    // match is just the status flip below.
    if let Some(ds) = &input.detailed_score {
        let record = match_score_to_record(ds, None);
        dao.put_match_score(&match_id, &record)
            .await
            .map_err(dao_internal)?;
    }

    // Side renames, validated above — folded into the same `UpdateItem`
    // call as the rest of the metadata below so the two are atomic
    // together (both land, or neither does).
    let side_name_updates: Vec<(String, Option<String>)> = input
        .side_names
        .iter()
        .flatten()
        .map(|r| (r.side_id.clone(), r.name.clone()))
        .collect();

    let side_colour_updates: Vec<(String, Option<String>)> = input
        .side_colours
        .iter()
        .flatten()
        .map(|r| (r.side_id.clone(), r.colour.clone()))
        .collect();

    // Apply metadata + resolved score + side renames/recolours in one update.
    dao.update_match_meta(
        &match_id,
        input.name.as_deref(),
        input.description.as_deref(),
        status_override,
        resulting_starts_at.as_deref(),
        confirmed_score_override,
        if clear_pending_score {
            Some(None)
        } else {
            pending_score.map(Some)
        },
        header_photos,
        input.format.as_ref().map(match_format_to_record),
        input.location.as_ref().map(location_to_record),
        ranked_change,
        &side_name_updates,
        &side_colour_updates,
    )
    .await
    .map_err(|e| match e {
        dao::DaoError::NotFound(_) => Error::from_string("match not found", StatusCode::NOT_FOUND),
        other => dao_internal(other),
    })?;

    // Join settings — validated and admin-gated above. Its own call
    // rather than folded into `update_match_meta`: unlike the side
    // renames above, these aren't coupled to the rest of that update, so
    // no atomicity is lost by it being separate.
    if input.allow_unassigned.is_some() || !side_join_settings.is_empty() {
        dao.update_match_join_settings(&match_id, input.allow_unassigned, &side_join_settings)
            .await
            .map_err(|e| match e {
                dao::DaoError::NotFound(_) => {
                    Error::from_string("match not found", StatusCode::NOT_FOUND)
                }
                other => dao_internal(other),
            })?;
    }

    // Roster: add ad-hoc players (no invitation) then apply side reassigns.
    if let Some(added) = &input.added_players {
        for p in added {
            let player = dao::records::MatchPlayerRecord {
                player_id: p.player_id.clone().unwrap_or_else(new_id),
                user_id: p.user_id.clone(),
                display_name: p.display_name.clone(),
                side_id: p.side_id.clone(),
                is_member_of_team: None,
                invitation: None,
                joined_via: None,
            };
            dao.add_match_player_tx(&match_id, &player)
                .await
                .map_err(dao_internal)?;
        }
    }
    if let Some(removed_ids) = &input.removed_player_ids {
        let removed: Vec<dao::records::MatchPlayerRecord> = agg
            .players
            .iter()
            .filter(|p| removed_ids.contains(&p.player_id))
            .cloned()
            .collect();
        dao.remove_match_players(&match_id, &removed)
            .await
            .map_err(dao_internal)?;
    }
    if let Some(assignments) = &input.side_assignments {
        // Reassign an existing player's side. Fetch current roster (after
        // any adds/removes above) to preserve the player's other fields.
        let current = dao.get_match(&match_id).await.map_err(dao_internal)?;
        if let Some(agg) = current {
            for a in assignments {
                if let Some(existing) = agg.players.iter().find(|p| p.player_id == a.player_id) {
                    let old_side_id = existing.side_id.clone();
                    let user_id = existing.user_id.clone();
                    let mut updated = existing.clone();
                    updated.side_id = a.side_id.clone();
                    dao.reassign_match_player_tx(&match_id, &updated, old_side_id.as_deref())
                        .await
                        .map_err(dao_internal)?;

                    // Moving off a side revokes any `SideAdmin` grant for
                    // the side they left, by default — see
                    // `MatchRecord::side_authority`'s doc comment.
                    if old_side_id != updated.side_id
                        && let (Some(old_side_id), Some(user_id)) = (&old_side_id, &user_id)
                        && let Some(admins) = agg.match_.side_authority.get(old_side_id)
                        && admins.iter().any(|u| u == user_id)
                    {
                        let remaining: Vec<String> =
                            admins.iter().filter(|u| *u != user_id).cloned().collect();
                        dao.set_side_admins(&match_id, old_side_id, &remaining)
                            .await
                            .map_err(dao_internal)?;
                    }
                }
            }
        }
    }
    // A roster change can move players between sides (or add/remove them) —
    // refresh each side's cached roster preview once from the now-current
    // roster, rather than per player_id above. (Headcounts themselves are
    // already right: `add_match_player_tx`/`reassign_match_player_tx`/
    // `remove_match_players` each maintain them atomically alongside their
    // own write, above.)
    if input.added_players.is_some()
        || input.side_assignments.is_some()
        || input.removed_player_ids.is_some()
    {
        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;
    }

    // Return the updated aggregate.
    let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
        Some(a) => a,
        None => {
            return Ok(UpdateMatchResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        }
    };
    let i_liked = dao
        .has_liked_match(&match_id, &uid)
        .await
        .map_err(dao_internal)?;
    let tournaments = tournaments_for_matches(dao, [&agg.match_]).await?;
    let mut m = match_from_records(&agg.match_, &agg.sides, &agg.players, i_liked, &tournaments);
    m.viewer_role =
        caller_match_authority_role(&agg.match_, &uid).map(match_player_role_from_record);
    sign_match_headers(assets, &mut m);
    let m = hydrate_match(dao, m).await?;
    Ok(UpdateMatchResponse::Match(Json(m)))
}
