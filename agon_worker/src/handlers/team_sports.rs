//! Inline handler: keep every sport a team plays on its `TeamRecord.sports`.
//!
//! When a match's `#META` is written with a team on one of its sides, the
//! match's sport is appended to that team's sport list if it isn't there
//! (`Dao::add_team_sport`, a conditional update, so replays are harmless).
//! That's what makes a new sport show up on the team's page without anyone
//! setting it; managers only choose the order.
//!
//! Only the sport and the sides' team ids matter, and both are read straight
//! from the stream images, so the common writes that change neither (likes,
//! comments, scores, live updates) are skipped without a read or a write.

use std::collections::BTreeSet;

use agon_services_core::dao::Dao;
use agon_services_core::dao::keys::{Pk, Sk};
use serde::Deserialize;

use crate::error::WorkerResult;
use crate::event::{ChangeEvent, Image};

pub async fn handle(dao: &Dao, ev: &ChangeEvent) -> WorkerResult<()> {
    if ev.kind.is_remove() {
        return Ok(());
    }
    let (Pk::Match(_), Sk::Meta) = (&ev.pk, &ev.sk) else {
        return Ok(());
    };
    let Some(new) = ev.new_image.as_ref().and_then(sport_teams) else {
        return Ok(());
    };
    if ev.old_image.as_ref().and_then(sport_teams).as_ref() == Some(&new) {
        return Ok(());
    }
    for team_id in &new.team_ids {
        if dao.add_team_sport(team_id, &new.sport).await? {
            tracing::info!(team_id = %team_id, sport = %new.sport, "team sports: added");
        }
    }
    Ok(())
}

/// A match's sport and the teams on its sides.
#[derive(Debug, PartialEq, Eq)]
struct SportTeams {
    sport: String,
    team_ids: BTreeSet<String>,
}

/// The two `MatchRecord` fields this handler reads; everything else in the
/// image is ignored.
#[derive(Deserialize)]
struct MatchImage {
    match_type: String,
    #[serde(default)]
    sides: std::collections::HashMap<String, SideImage>,
}

#[derive(Deserialize)]
struct SideImage {
    #[serde(default)]
    team_id: Option<String>,
}

/// `None` for an image that isn't a readable match (it then gets no sport).
fn sport_teams(image: &Image) -> Option<SportTeams> {
    let m: MatchImage = serde_dynamo::from_item(image.clone()).ok()?;
    Some(SportTeams {
        sport: m.match_type,
        team_ids: m.sides.into_values().filter_map(|s| s.team_id).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(json: serde_json::Value) -> Image {
        serde_json::from_value(json).expect("image")
    }

    fn match_image(sport: &str, teams: &[Option<&str>]) -> Image {
        let sides: serde_json::Map<String, serde_json::Value> = teams
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut side = serde_json::Map::new();
                side.insert(
                    "side_id".into(),
                    serde_json::json!({ "S": format!("s{i}") }),
                );
                if let Some(t) = t {
                    side.insert("team_id".into(), serde_json::json!({ "S": t }));
                }
                (format!("s{i}"), serde_json::json!({ "M": side }))
            })
            .collect();
        image(serde_json::json!({
            "match_type": { "S": sport },
            "name": { "S": "A match" },
            "like_count": { "N": "3" },
            "sides": { "M": sides }
        }))
    }

    #[test]
    fn reads_the_sport_and_the_team_sides_only() {
        let st = sport_teams(&match_image("netball", &[Some("t1"), None, Some("t2")])).unwrap();
        assert_eq!(st.sport, "netball");
        assert_eq!(
            st.team_ids,
            BTreeSet::from(["t1".to_string(), "t2".to_string()])
        );
    }

    #[test]
    fn a_like_changes_nothing_this_handler_reads() {
        let old = sport_teams(&match_image("football", &[Some("t1"), Some("t2")]));
        let mut liked = match_image("football", &[Some("t1"), Some("t2")]);
        liked.insert(
            "like_count".into(),
            serde_json::from_value(serde_json::json!({ "N": "4" })).unwrap(),
        );
        assert_eq!(old, sport_teams(&liked));
    }

    #[test]
    fn a_new_team_or_sport_is_a_change() {
        let before = sport_teams(&match_image("football", &[Some("t1"), None]));
        // A bracket slot filled with a team, or the sport corrected.
        assert_ne!(
            before,
            sport_teams(&match_image("football", &[Some("t1"), Some("t2")]))
        );
        assert_ne!(
            before,
            sport_teams(&match_image("cricket", &[Some("t1"), None]))
        );
    }

    #[test]
    fn an_unreadable_image_is_skipped() {
        assert_eq!(
            sport_teams(&image(serde_json::json!({ "name": { "S": "x" } }))),
            None
        );
    }
}
