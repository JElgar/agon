//! Translate client roster references once, then reuse them for invitations and scoring.
use super::{tournament::Squads, validation::Operation};
use crate::invites::build_invited_player;
use crate::mapping::dao_internal;
use crate::models::{CreateMatchInput, CreateMatchSideInput, SetPlayerSideInput, UpdateMatchInput};
use crate::util::new_id;
use agon_services_core::dao::{
    self,
    match_ops::MatchAggregate,
    records::{InvitationRecord, MatchPlayerRecord, MatchSideRecord},
};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Roster {
    pub sides: HashMap<String, MatchSideRecord>,
    pub side_ids: HashMap<String, String>,
    pub players: Vec<MatchPlayerRecord>,
    pub player_ids: HashMap<String, String>,
    pub invitations: Vec<InvitationRecord>,
    pub creator: Option<(String, String)>,
}

fn player(
    player_id: Option<String>,
    user_id: Option<String>,
    display_name: Option<String>,
    side_id: Option<String>,
) -> MatchPlayerRecord {
    MatchPlayerRecord {
        player_id: player_id.unwrap_or_else(new_id),
        user_id,
        display_name,
        side_id,
        is_member_of_team: None,
        invitation: None,
        joined_via: None,
    }
}

impl Roster {
    fn add_sides(&mut self, sides: &[CreateMatchSideInput]) {
        for side in sides {
            let side_id = new_id();
            self.side_ids
                .insert(side.client_id.clone(), side_id.clone());
            self.sides.insert(
                side_id.clone(),
                MatchSideRecord {
                    side_id,
                    team_id: side.team_id.clone(),
                    // Validated above: a name is only allowed here without a
                    // team, or alongside a team shared with another side (to
                    // tell the two apart) — never a lone team-assigned side.
                    name: side.name.clone(),
                    colour: side.colour.clone(),
                    max_players: side.max_players,
                    team_join_enabled: side.team_join_enabled.unwrap_or(false),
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
    }

    fn invite(
        &mut self,
        input: &CreateMatchInput,
        match_id: &str,
        uid: &str,
        now: &str,
    ) -> Result<(), String> {
        if input
            .invites
            .iter()
            .any(|invite| invite.invited_user_ids.iter().any(|id| id == uid))
        {
            return Err(
                "you can't invite yourself to a match; set creator_side_client_id to play in it"
                    .into(),
            );
        }
        for invite in &input.invites {
            let side_id = invite
                .side_client_id
                .as_ref()
                .and_then(|id| self.side_ids.get(id).cloned());
            let users = invite
                .invited_user_ids
                .iter()
                .map(|id| (id, Some(id.clone()), None));
            let guests = invite
                .invited_externals
                .iter()
                .map(|g| (&g.client_id, None, Some(g.name.clone())));
            for (reference, user_id, name) in users.chain(guests) {
                let (player, invitation) = build_invited_player(
                    match_id,
                    &input.name,
                    uid,
                    side_id.clone(),
                    user_id,
                    name,
                    invite.reserve_spot.unwrap_or(false),
                    now,
                );
                self.player_ids
                    .insert(reference.clone(), player.player_id.clone());
                self.players.push(player);
                self.invitations.push(invitation);
            }
        }
        Ok(())
    }

    fn validate(&self, sides: &[CreateMatchSideInput]) -> Result<(), String> {
        for side in sides {
            let id = &self.side_ids[&side.client_id];
            // A pending invitation gives the side a player but only reserves
            // capacity if the invitation actually occupies a slot.
            let mut assigned = self
                .players
                .iter()
                .filter(|p| p.side_id.as_ref() == Some(id))
                .peekable();
            if assigned.peek().is_none() {
                Operation::Create.empty_side(
                    &side.client_id,
                    side.team_id.as_deref(),
                    side.name.as_deref(),
                )?;
            }
            if let Some(max) = side.max_players {
                let count = assigned.filter(|p| p.occupies_slot()).count() as u32;
                Operation::Create.capacity(&side.client_id, count, max)?;
            }
        }
        Ok(())
    }
}

pub(super) fn build(
    input: &CreateMatchInput,
    uid: &str,
    match_id: &str,
    now: &str,
    squads: &Squads,
) -> Result<Roster, String> {
    let mut roster = Roster::default();
    roster.add_sides(&input.sides);
    for (client_id, squad) in &squads.by_side {
        let id = &roster.side_ids[client_id];
        for user_id in squads.members.get(squad).into_iter().flatten() {
            roster
                .players
                .push(player(None, Some(user_id.clone()), None, Some(id.clone())));
        }
    }
    if let Some(client_id) = &input.creator_side_client_id {
        let side = roster
            .side_ids
            .get(client_id)
            .ok_or("creator_side_client_id references an unknown side")?;
        let creator = player(None, Some(uid.to_owned()), None, Some(side.clone()));
        roster.creator = Some((creator.player_id.clone(), side.clone()));
        roster
            .player_ids
            .insert(uid.to_owned(), creator.player_id.clone());
        roster.players.push(creator);
    }
    roster.invite(input, match_id, uid, now)?;
    roster.validate(&input.sides)?;
    Ok(roster)
}

/// Check guest IDs before any part of the edit is written. Reusing the pool
/// entry's ID keeps a guest's standings together across rotating rounds.
pub(super) async fn invalid_guest(
    dao: &dao::Dao,
    agg: &MatchAggregate,
    input: &UpdateMatchInput,
) -> poem::Result<Option<String>> {
    for player in input.added_players.iter().flatten() {
        let Some(id) = &player.player_id else {
            continue;
        };
        if player.user_id.is_none()
            && let Some(tournament_id) = &agg.match_.tournament_id
            && dao
                .get_tournament_entry(tournament_id, id)
                .await
                .map_err(dao_internal)?
                .is_some_and(|entry| entry.display_name.is_some())
        {
            continue;
        }
        return Ok(Some(format!(
            "`{id}` is not a guest of this match's tournament"
        )));
    }
    Ok(None)
}

pub(super) async fn apply_edits(
    dao: &dao::Dao,
    agg: &MatchAggregate,
    input: &UpdateMatchInput,
) -> poem::Result<()> {
    let match_id = &agg.match_.id;
    for p in input.added_players.iter().flatten() {
        let added = player(
            p.player_id.clone(),
            p.user_id.clone(),
            p.display_name.clone(),
            p.side_id.clone(),
        );
        dao.add_match_player_tx(match_id, &added)
            .await
            .map_err(dao_internal)?;
    }
    if let Some(removed_ids) = &input.removed_player_ids {
        let removed: Vec<dao::records::MatchPlayerRecord> = agg
            .players
            .iter()
            .filter(|p| removed_ids.contains(&p.player_id))
            .cloned()
            .collect();
        dao.remove_match_players(match_id, &removed)
            .await
            .map_err(dao_internal)?;
    }

    if let Some(assignments) = &input.side_assignments {
        reassign(dao, match_id, assignments).await?;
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
        dao.refresh_side_roster_previews(match_id)
            .await
            .map_err(dao_internal)?;
    }

    Ok(())
}

async fn reassign(
    dao: &dao::Dao,
    match_id: &str,
    assignments: &[SetPlayerSideInput],
) -> poem::Result<()> {
    // Reassign an existing player's side. Fetch current roster (after
    // any adds/removes above) to preserve the player's other fields.
    let current = dao.get_match(match_id).await.map_err(dao_internal)?;
    if let Some(agg) = current {
        for a in assignments {
            if let Some(existing) = agg.players.iter().find(|p| p.player_id == a.player_id) {
                let old_side_id = existing.side_id.clone();
                let user_id = existing.user_id.clone();
                let mut updated = existing.clone();
                updated.side_id = a.side_id.clone();
                dao.reassign_match_player_tx(match_id, &updated, old_side_id.as_deref())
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
                    dao.set_side_admins(match_id, old_side_id, &remaining)
                        .await
                        .map_err(dao_internal)?;
                }
            }
        }
    }

    Ok(())
}
