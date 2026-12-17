//! Offline preview data. Replace the fixture with API data when sign-in is ready.
use agon_core::home::{
    Attendance, FeedEntry, HomeInput, SeasonStats, SportRecord, SportSummary, home_sections,
};
use serde::Deserialize;
use std::collections::HashMap;

// Mirror only the boundary types. The core has no dependency on UniFFI.
#[uniffi::remote(Enum)]
enum Attendance {
    Going,
    Invited,
    CanJoin,
}

#[uniffi::remote(Record)]
struct SeasonStats {
    played: u32,
    won: u32,
    win_percent: Option<u32>,
}

#[uniffi::remote(Record)]
struct SportSummary {
    sport: String,
    stats: SeasonStats,
}

#[derive(Clone, Deserialize, uniffi::Record)]
pub struct MatchResult {
    pub home: String,
    pub away: String,
    pub home_score: u32,
    pub away_score: u32,
}

#[derive(Clone, uniffi::Record)]
pub struct MatchPreview {
    pub id: String,
    pub name: String,
    pub sport: String,
    pub location: String,
    pub starts_at: i64,
    pub attendance: Option<Attendance>,
    pub total_player_count: u32,
    pub result: Option<MatchResult>,
}

#[derive(uniffi::Record)]
pub struct HomeSnapshot {
    pub name: String,
    pub handle: String,
    pub initials: String,
    pub overall: SeasonStats,
    pub sports: Vec<SportSummary>,
    pub upcoming: Vec<MatchPreview>,
    pub activity: Vec<MatchPreview>,
}

#[derive(Deserialize)]
struct Sample {
    name: String,
    handle: String,
    overall: Overall,
    sports: Vec<SportRecord>,
    matches: Vec<SampleMatch>,
}

#[derive(Deserialize)]
struct Overall {
    played: u32,
    won: u32,
}

#[derive(Deserialize)]
struct SampleMatch {
    id: String,
    name: String,
    sport: String,
    location: String,
    starts_in_hours: i32,
    #[serde(default)]
    viewer_is_going: bool,
    #[serde(default)]
    viewer_invitation_pending: bool,
    total_player_count: u32,
    result: Option<MatchResult>,
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SampleError {
    #[error("Invalid sample data")]
    InvalidData,
}

#[uniffi::export]
pub fn sample_home(now_seconds: i64, empty: bool) -> Result<HomeSnapshot, SampleError> {
    let mut sample: Sample =
        serde_json::from_str(include_str!("../../agon_mobile_tests/input/home.json"))
            .map_err(|_| SampleError::InvalidData)?;
    if empty {
        sample.overall = Overall { played: 0, won: 0 };
        sample.sports.clear();
        sample.matches.clear();
    }
    let mut cards = HashMap::new();
    let mut matches = Vec::new();
    for m in sample.matches {
        let entry = FeedEntry {
            id: m.id.clone(),
            starts_at: now_seconds.saturating_add(i64::from(m.starts_in_hours) * 3600),
            scheduled: m.result.is_none(),
            viewer_is_going: m.viewer_is_going,
            viewer_invitation_pending: m.viewer_invitation_pending,
            viewer_can_join_side_ids: vec![],
        };
        let card = MatchPreview {
            id: m.id,
            name: m.name,
            sport: m.sport,
            location: m.location,
            starts_at: entry.starts_at,
            attendance: entry.attendance(),
            total_player_count: m.total_player_count,
            result: m.result,
        };
        if cards.insert(entry.id.clone(), card).is_some() {
            return Err(SampleError::InvalidData);
        }
        matches.push(entry);
    }
    let sections = home_sections(
        HomeInput {
            matches,
            played: sample.overall.played,
            won: sample.overall.won,
            sports: sample.sports,
        },
        now_seconds,
    );
    let resolve = |ids: Vec<String>| {
        ids.into_iter()
            .map(|id| cards.get(&id).cloned().ok_or(SampleError::InvalidData))
            .collect::<Result<Vec<_>, _>>()
    };
    Ok(HomeSnapshot {
        initials: sample
            .name
            .split_whitespace()
            .filter_map(|part| part.chars().next())
            .take(2)
            .collect(),
        name: sample.name,
        handle: sample.handle,
        overall: sections.overall,
        sports: sections.sports,
        upcoming: resolve(sections.upcoming)?,
        activity: resolve(sections.activity)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_clients_get_the_same_season_and_feed() {
        let home = sample_home(0, false).unwrap();
        assert_eq!(home.initials, "ME");
        assert_eq!(home.overall.win_percent, Some(63));
        assert_eq!(home.sports[0].sport, "Football");
        assert_eq!(home.upcoming[0].attendance, Some(Attendance::Going));
        assert_eq!(home.upcoming[1].attendance, Some(Attendance::Invited));
        assert_eq!(home.activity.len(), 2);
        assert_eq!(home.activity[0].result.as_ref().unwrap().home_score, 4);
        let empty = sample_home(0, true).unwrap();
        assert!(empty.upcoming.is_empty() && empty.activity.is_empty() && empty.sports.is_empty());
        assert_eq!(empty.overall.win_percent, None);
    }
}
