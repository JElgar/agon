//! Side and format rules shared by new matches and edits.
use crate::mapping::{has_roster_identity, match_format_sport_tag};
use crate::match_format::MatchFormat;
use crate::models::{CreateMatchSideInput, UpdateMatchInput};
use agon_services_core::dao::match_ops::MatchAggregate;
use std::collections::{HashMap, HashSet};

pub(super) fn check_format(sport: &str, format: Option<&MatchFormat>) -> Result<(), String> {
    if let Some(tag) = format.map(match_format_sport_tag)
        && tag != sport
    {
        return Err(format!("format is for `{tag}` but match is `{sport}`"));
    }
    Ok(())
}

/// Client IDs on creation, persisted IDs on edit. Neither form needs
/// database access to decide whether two sides share a team.
struct Side<'a> {
    id: &'a str,
    team: Option<&'a str>,
}

impl Side<'_> {
    fn check_override(&self, sides: &[Side<'_>], field: &str) -> Result<(), String> {
        if self.team.is_some()
            && !sides
                .iter()
                .any(|other| other.id != self.id && other.team == self.team)
        {
            return Err(format!(
                "side `{}` can't have both a {field} and a team unless another side shares that team",
                self.id
            ));
        }
        Ok(())
    }

    fn colour(&self, sides: &[Side<'_>], colour: Option<&str>) -> Result<(), String> {
        match (self.team, colour) {
            (None, None) => Err(format!(
                "side `{}` needs a colour when it has no team",
                self.id
            )),
            (Some(_), Some(_)) => self.check_override(sides, "colour"),
            _ => Ok(()),
        }
    }
}

fn has_identity(name: Option<&str>, capacity: Option<u32>) -> bool {
    name.is_some_and(|name| !name.trim().is_empty()) || has_roster_identity(capacity)
}

fn check_identity(
    id: &str,
    name: Option<&str>,
    capacity: Option<u32>,
    previous: Option<(Option<&str>, Option<u32>)>,
) -> Result<(), String> {
    // An unrelated edit must still work on unnamed sides predating the cap rule.
    if has_identity(name, capacity) || previous.is_some_and(|(n, c)| !has_identity(n, c)) {
        return Ok(());
    }
    Err(format!(
        "side `{id}` needs a name unless it has a team or a max_players of 2 or less"
    ))
}

/// The rules are the same, but clients expect the original error text
/// for the operation they requested.
pub(super) enum Operation {
    Create,
    Edit,
}

impl Operation {
    /// Even a small side cannot derive a name from an empty roster.
    pub(super) fn empty_side(
        self,
        id: &str,
        team: Option<&str>,
        name: Option<&str>,
    ) -> Result<(), String> {
        if team.is_none() && name.is_none() {
            let verb = match self {
                Self::Create => "has",
                Self::Edit => "would have",
            };
            return Err(format!(
                "side `{id}` {verb} no players, so it needs a name or a team"
            ));
        }
        Ok(())
    }

    pub(super) fn capacity(self, id: &str, count: u32, max: u32) -> Result<(), String> {
        if count <= max {
            return Ok(());
        }
        Err(match self {
            Self::Create => {
                format!("side `{id}` has {count} players, over its max_players of {max}")
            }
            Self::Edit => format!(
                "side `{id}` already has {count} players, over the requested max_players of {max}"
            ),
        })
    }
}

pub(super) fn new_sides(
    input: &[CreateMatchSideInput],
    squads: &HashMap<String, u32>,
) -> Result<(), String> {
    if input.len() < 2 {
        return Err("a match must have at least two sides".into());
    }
    let sides: Vec<_> = input
        .iter()
        .map(|s| Side {
            id: &s.client_id,
            team: s.team_id.as_deref(),
        })
        .collect();
    // Keep the existing first-error order across the whole request.
    for (side, original) in sides.iter().zip(input) {
        if original.name.is_some() && !squads.contains_key(side.id) {
            side.check_override(&sides, "name")?;
        }
    }
    for side in input.iter().filter(|s| s.team_id.is_none()) {
        check_identity(
            &side.client_id,
            side.name.as_deref(),
            side.max_players,
            None,
        )?;
    }
    for (side, original) in sides.iter().zip(input) {
        if side.team.is_none() || !squads.contains_key(side.id) {
            side.colour(&sides, original.colour.as_deref())?;
        }
    }
    Ok(())
}

pub(super) type JoinSettings = (String, Option<u32>, bool);

pub(super) fn join_settings(
    agg: &MatchAggregate,
    input: &UpdateMatchInput,
) -> Result<Vec<JoinSettings>, String> {
    let mut settings = Vec::new();
    for u in input.side_join_settings.iter().flatten() {
        let Some(side) = agg.sides.iter().find(|s| s.side_id == u.side_id) else {
            return Err(format!("side `{}` is not part of this match", u.side_id));
        };
        if let Some(max) = u.max_players {
            Operation::Edit.capacity(&u.side_id, side.player_count, max)?;
        }
        settings.push((u.side_id.clone(), u.max_players, u.team_join_enabled));
    }
    Ok(settings)
}

pub(super) fn edited_sides(
    agg: &MatchAggregate,
    input: &UpdateMatchInput,
    settings: &[JoinSettings],
) -> Result<(), String> {
    let sides: Vec<_> = agg
        .sides
        .iter()
        .map(|s| Side {
            id: &s.side_id,
            team: s.team_id.as_deref(),
        })
        .collect();
    let find = |id: &str| {
        sides
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| format!("side `{id}` is not part of this match"))
    };
    for rename in input.side_names.iter().flatten() {
        let side = find(&rename.side_id)?;
        if rename.name.is_some() {
            side.check_override(&sides, "name")?;
        }
    }
    for change in input.side_colours.iter().flatten() {
        find(&change.side_id)?.colour(&sides, change.colour.as_deref())?;
    }
    let name_after = |id: &str| {
        input
            .side_names
            .iter()
            .flatten()
            .find(|r| r.side_id == id)
            .map(|r| r.name.as_deref())
    };
    if input.added_players.is_some()
        || input.removed_player_ids.is_some()
        || input.side_assignments.is_some()
        || input.side_names.is_some()
    {
        let occupied = occupied_sides(agg, input);
        for side in &agg.sides {
            if !occupied.contains(side.side_id.as_str()) {
                let name = name_after(&side.side_id).unwrap_or(side.name.as_deref());
                Operation::Edit.empty_side(&side.side_id, side.team_id.as_deref(), name)?;
            }
        }
    }
    for side in agg.sides.iter().filter(|s| s.team_id.is_none()) {
        let name = name_after(&side.side_id).unwrap_or(side.name.as_deref());
        let max = settings
            .iter()
            .find(|(id, _, _)| *id == side.side_id)
            .map_or(side.max_players, |(_, max, _)| *max);
        check_identity(
            &side.side_id,
            name,
            max,
            Some((side.name.as_deref(), side.max_players)),
        )?;
    }
    Ok(())
}

fn occupied_sides<'a>(agg: &'a MatchAggregate, input: &'a UpdateMatchInput) -> HashSet<&'a str> {
    let removed: HashSet<&str> = input
        .removed_player_ids
        .iter()
        .flatten()
        .map(String::as_str)
        .collect();
    let reassigned: HashMap<&str, &Option<String>> = input
        .side_assignments
        .iter()
        .flatten()
        .map(|a| (a.player_id.as_str(), &a.side_id))
        .collect();

    agg.players
        .iter()
        .filter(|p| !removed.contains(p.player_id.as_str()))
        .filter_map(|p| {
            reassigned
                .get(p.player_id.as_str())
                .copied()
                .unwrap_or(&p.side_id)
                .as_deref()
        })
        .chain(
            input
                .added_players
                .iter()
                .flatten()
                .filter_map(|p| p.side_id.as_deref()),
        )
        .collect()
}
