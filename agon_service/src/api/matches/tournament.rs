//! Resolve tournament entries before applying the normal match rules.
use crate::mapping::{dao_internal, match_type_tag};
use crate::match_rules::tournament_team_side_refusal;
use crate::models::{CreateMatchInput, CreateMatchSideInput};
use crate::permissions::caller_is_tournament_admin;
use agon_services_core::dao;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Resolved {
    pub squads: Squads,
    // The creation transaction allocates the round against this snapshot.
    pub rotating: Option<dao::records::TournamentRecord>,
}

#[derive(Default)]
pub(super) struct Squads {
    pub by_side: HashMap<String, u32>,
    pub members: HashMap<u32, Vec<String>>,
}

/// For player tournaments, turn squad numbers into team IDs and remember
/// the entrants who should start on each side without an invitation.
pub(super) async fn resolve_sides(
    dao: &dao::Dao,
    uid: &str,
    input: &mut CreateMatchInput,
) -> poem::Result<Result<Resolved, String>> {
    let mut resolved = Resolved::default();
    let Some(tournament_id) = &input.tournament_id else {
        let refusal =
            tournament_team_side_refusal(dao, input.sides.iter().filter_map(|s| s.team_id.clone()))
                .await?;
        return Ok(match refusal {
            Some(msg) => Err(msg),
            None => Ok(resolved),
        });
    };
    let Some(tournament) = dao
        .get_tournament(tournament_id)
        .await
        .map_err(dao_internal)?
    else {
        return Ok(Err("tournament not found".into()));
    };
    if !caller_is_tournament_admin(&tournament, uid) {
        return Ok(Err(
            "only the tournament's owner or an admin can add a match to it".into(),
        ));
    }
    if tournament.status != "in_progress" {
        return Ok(Err(format!(
            "tournament is `{}`, not `in_progress`",
            tournament.status
        )));
    }
    if tournament.format == dao::records::TournamentFormatRecord::Rotating {
        if input
            .sides
            .iter()
            .any(|s| s.team_id.is_some() || s.tournament_squad.is_some())
        {
            return Ok(Err(
                "a round of a rotating tournament has ad-hoc sides, with no team or squad".into(),
            ));
        }
        let sport = match_type_tag(&input.match_type);
        if sport != tournament.match_type {
            return Ok(Err(format!(
                "tournament is for `{}`, not `{}`",
                tournament.match_type, sport
            )));
        }
        resolved.rotating = Some(tournament);
        return Ok(Ok(resolved));
    }
    if tournament.format != dao::records::TournamentFormatRecord::League
        || tournament.generation != dao::records::TournamentGenerationRecord::Manual
    {
        return Ok(Err(
            "matches can only be added one at a time to a manual-generation league tournament"
                .into(),
        ));
    }
    let mut accepted_entrant_ids = HashSet::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = dao
            .list_tournament_entries(tournament_id, cursor.as_deref(), 50)
            .await
            .map_err(dao_internal)?;
        for e in page.items {
            if e.status != "accepted" {
                continue;
            }
            accepted_entrant_ids.insert(e.entrant_id.clone());
            if let Some(squad) = e.squad {
                resolved
                    .squads
                    .members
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

    for side in &mut input.sides {
        if let Err(msg) = resolve_side(
            side,
            tournament_id,
            &tournament.entry_audience,
            &accepted_entrant_ids,
            &mut resolved.squads,
        ) {
            return Ok(Err(msg));
        }
    }
    Ok(Ok(resolved))
}

fn resolve_side(
    side: &mut CreateMatchSideInput,
    tournament_id: &str,
    audience: &dao::records::TournamentEntryAudienceRecord,
    accepted_entrant_ids: &HashSet<String>,
    squads: &mut Squads,
) -> Result<(), String> {
    match audience {
        dao::records::TournamentEntryAudienceRecord::Teams => {
            if side.tournament_squad.is_some() {
                return Err("tournament_squad only applies to a teamless tournament".into());
            }
            let Some(team_id) = &side.team_id else {
                return Err(format!(
                    "side `{}` needs a team_id — this tournament's entrants are teams",
                    side.client_id
                ));
            };
            if !accepted_entrant_ids.contains(team_id) {
                return Err(format!(
                    "`{team_id}` is not an accepted entrant of this tournament"
                ));
            }
        }
        dao::records::TournamentEntryAudienceRecord::Players => {
            if side.team_id.is_some() {
                return Err(format!(
                    "side `{}` needs tournament_squad, not team_id — this tournament's entrants are players",
                    side.client_id
                ));
            }
            let Some(squad) = side.tournament_squad else {
                return Err(format!(
                    "side `{}` needs tournament_squad — this tournament's entrants are players",
                    side.client_id
                ));
            };
            if !squads.members.contains_key(&squad) {
                return Err(format!(
                    "no accepted entrants are assigned to squad {squad}"
                ));
            }
            // The squad's tournament team, created when the
            // tournament started. The side shows the team's name
            // and colour, so nothing is copied onto it.
            squads.by_side.insert(side.client_id.clone(), squad);

            side.team_id = Some(dao::records::squad_team_id(tournament_id, squad));
            side.name = None;
            side.colour = None;
            side.team_join_enabled = Some(false);
            side.tournament_squad = None;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agon_services_core::dao::records::TournamentEntryAudienceRecord;

    #[test]
    fn player_tournament_only_resolves_a_squad_with_accepted_members() {
        let mut side = CreateMatchSideInput {
            client_id: "home".into(),
            team_id: None,
            tournament_squad: Some(2),
            name: Some("Hosts".into()),
            colour: Some("red".into()),
            team_join_enabled: Some(true),
            max_players: Some(3),
        };
        let mut squads = Squads::default();
        let audience = TournamentEntryAudienceRecord::Players;
        let entrants = HashSet::from(["p".to_string()]);
        assert!(resolve_side(&mut side, "cup", &audience, &entrants, &mut squads).is_err());
        squads.members.insert(2, vec!["p".into()]);
        resolve_side(&mut side, "cup", &audience, &entrants, &mut squads).unwrap();
        assert_eq!(side.team_id, Some(dao::records::squad_team_id("cup", 2)));
        assert_eq!(squads.by_side["home"], 2);
        assert_eq!(side.max_players, Some(3));
        assert_eq!(side.team_join_enabled, Some(false));
        assert!(side.name.is_none() && side.colour.is_none() && side.tournament_squad.is_none());
    }
}
