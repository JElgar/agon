//! UniFFI library for the native clients. All balancing stays in agon_core.
use agon_core::team_builder::{
    PlanInput, plan,
    plan::{DisplayedRating, PlanPlayer, Scope},
    solver::Method,
};

mod home;
uniffi::setup_scaffolding!();
agon_design::uniffi_reexport_scaffolding!();

#[derive(uniffi::Record, serde::Deserialize)]
pub struct Player {
    pub id: String,
    pub rating: i32,
    pub confidence: u32,
    pub matches: u32,
}

#[derive(Debug, uniffi::Record)]
pub struct Team {
    pub ids: Vec<String>,
    pub average: Option<i32>,
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum TeamError {
    #[error("Choose at least two players")]
    TooFewPlayers,
    #[error("Player IDs must be unique and non-empty")]
    InvalidId,
    #[error("{detail}")]
    Build { detail: String },
}

/// Split rated players into two balanced teams. Reuse a seed to reproduce a draw.
#[uniffi::export]
pub fn auto_assign(players: Vec<Player>, seed: u64) -> Result<Vec<Team>, TeamError> {
    if players.len() < 2 {
        return Err(TeamError::TooFewPlayers);
    }
    let mut ids = std::collections::HashSet::new();
    if players
        .iter()
        .any(|p| p.id.trim().is_empty() || !ids.insert(&p.id))
    {
        return Err(TeamError::InvalidId);
    }
    let input = PlanInput {
        players: players
            .into_iter()
            .map(|p| PlanPlayer {
                id: p.id,
                rating: Some(DisplayedRating {
                    rating: p.rating.into(),
                    confidence: p.confidence.into(),
                    matches_rated: p.matches.into(),
                }),
                record: Default::default(),
                guest: false,
                level: None,
                current_side: None,
                pinned_side: None,
            })
            .collect(),
        caps: vec![None, None],
        method: Method::AutoBalanced,
        scope: Scope::Everyone,
        seed,
    };
    let output = plan(&input).map_err(|error| TeamError::Build {
        detail: error.to_string(),
    })?;
    Ok(output
        .sides
        .into_iter()
        .map(|side| Team {
            ids: side.players.into_iter().map(|p| p.id).collect(),
            average: side.average,
        })
        .collect())
}

/// Keep the mock roster out of both UI layers.
#[uniffi::export]
pub fn sample_draw(seed: u64) -> Result<Vec<Team>, TeamError> {
    let players: Vec<Player> = serde_json::from_str(include_str!(
        "../../agon_mobile_tests/input/roster.json"
    ))
    .map_err(|error| TeamError::Build {
        detail: error.to_string(),
    })?;
    if players.len() != 8 {
        return Err(TeamError::Build {
            detail: "Expected eight sample players".into(),
        });
    }
    auto_assign(players, seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roster() -> Vec<Player> {
        serde_json::from_str(include_str!("../../agon_mobile_tests/input/roster.json")).unwrap()
    }

    #[test]
    fn shared_draws_match_the_native_screens() {
        let expected: Vec<[Vec<String>; 2]> =
            serde_json::from_str(include_str!("../../agon_mobile_tests/expected/draws.json"))
                .unwrap();
        assert_eq!(expected.len(), 2);
        assert_ne!(expected[0], expected[1]);
        for (index, sides) in expected.into_iter().enumerate() {
            let teams = sample_draw(index as u64 + 1).unwrap();
            assert_eq!(teams.len(), sides.len());
            for (team, ids) in teams.iter().zip(sides) {
                assert_eq!(team.ids, ids);
                assert_eq!(team.average, Some(1500));
            }
        }
    }

    #[test]
    fn invalid_rosters() {
        assert!(matches!(
            auto_assign(vec![], 0),
            Err(TeamError::TooFewPlayers)
        ));
        let mut players = roster();
        players[0].id = players[1].id.clone();
        assert!(matches!(auto_assign(players, 0), Err(TeamError::InvalidId)));
    }
}
