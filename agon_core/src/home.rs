//! Feed and profile rules shared by clients. Times are Unix seconds.
//! The caller supplies the clock, viewer-specific data and API page order.
use serde::{Deserialize, Serialize};

const DAY: i64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[serde(rename_all = "snake_case")]
pub enum Attendance {
    Going,
    Invited,
    CanJoin,
}

/// Feed relevance is independent of whether the viewer has a side yet.
pub fn attendance(going: bool, invited: bool, can_join: bool) -> Option<Attendance> {
    if going {
        Some(Attendance::Going)
    } else if invited {
        Some(Attendance::Invited)
    } else if can_join {
        Some(Attendance::CanJoin)
    } else {
        None
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
pub struct FeedEntry {
    pub id: String,
    pub starts_at: i64,
    pub scheduled: bool,
    pub viewer_is_going: bool,
    pub viewer_invitation_pending: bool,
    pub viewer_can_join_side_ids: Vec<String>,
}

impl FeedEntry {
    pub fn attendance(&self) -> Option<Attendance> {
        attendance(
            self.viewer_is_going,
            self.viewer_invitation_pending,
            !self.viewer_can_join_side_ids.is_empty(),
        )
    }
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
pub struct SportRecord {
    pub sport: String,
    pub played: u32,
    pub won: u32,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(from_wasm_abi))]
pub struct HomeInput {
    pub matches: Vec<FeedEntry>,
    // Use the full summary, never infer season totals from one feed page.
    pub played: u32,
    pub won: u32,
    pub sports: Vec<SportRecord>,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
pub struct SeasonStats {
    pub played: u32,
    pub won: u32,
    pub win_percent: Option<u32>,
}

impl SeasonStats {
    fn new(played: u32, won: u32) -> Self {
        Self {
            played,
            won,
            win_percent: (played > 0)
                .then(|| (100.0 * f64::from(won) / f64::from(played)).round() as u32),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
pub struct SportSummary {
    pub sport: String,
    pub stats: SeasonStats,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi))]
pub struct HomeSections {
    pub upcoming: Vec<String>,
    pub activity: Vec<String>,
    pub overall: SeasonStats,
    pub sports: Vec<SportSummary>,
}

/// Keep the source match objects with the caller. A game within the next
/// day can appear in both sections, just as it does in the web feed.
pub fn home_sections(input: HomeInput, now: i64) -> HomeSections {
    let mut upcoming: Vec<_> = input
        .matches
        .iter()
        .filter(|m| {
            m.scheduled && m.starts_at >= now.saturating_sub(DAY) && m.attendance().is_some()
        })
        .collect();
    upcoming.sort_by_key(|m| m.starts_at);
    let upcoming = upcoming.into_iter().map(|m| m.id.clone()).collect();
    let activity = input
        .matches
        .into_iter()
        .filter(|m| !m.scheduled || m.starts_at <= now.saturating_add(DAY))
        .map(|m| m.id)
        .collect();
    let mut sports: Vec<_> = input
        .sports
        .into_iter()
        .filter(|s| s.played > 0)
        .map(|s| SportSummary {
            sport: s.sport,
            stats: SeasonStats::new(s.played, s.won),
        })
        .collect();
    sports.sort_by_key(|s| std::cmp::Reverse(s.stats.played));
    HomeSections {
        upcoming,
        activity,
        overall: SeasonStats::new(input.played, input.won),
        sports,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_relevance_cutoffs_and_feed_order() {
        let entry = |id: &str, starts_at| FeedEntry {
            id: id.into(),
            starts_at,
            scheduled: true,
            viewer_is_going: true,
            viewer_invitation_pending: false,
            viewer_can_join_side_ids: vec![],
        };
        let matches = vec![
            entry("later", DAY + 1),
            FeedEntry {
                viewer_is_going: false,
                viewer_invitation_pending: true,
                ..entry("invite", DAY)
            },
            FeedEntry {
                viewer_is_going: false,
                ..entry("following", 0)
            },
            FeedEntry {
                scheduled: false,
                ..entry("finished", 0)
            },
            FeedEntry {
                viewer_is_going: false,
                viewer_can_join_side_ids: vec!["a".into()],
                ..entry("open", -DAY)
            },
            entry("stale", -DAY - 1),
        ];
        let home = home_sections(
            HomeInput {
                matches,
                played: 0,
                won: 0,
                sports: vec![],
            },
            0,
        );
        assert_eq!(home.upcoming, ["open", "invite", "later"]);
        assert_eq!(
            home.activity,
            ["invite", "following", "finished", "open", "stale"]
        );
        assert_eq!(home.overall.win_percent, None);
        assert_eq!(attendance(true, true, true), Some(Attendance::Going));
        assert_eq!(attendance(false, true, true), Some(Attendance::Invited));
    }

    #[test]
    fn season_uses_summary_and_ranks_only_active_sports() {
        let sport = |name: &str, played, won| SportRecord {
            sport: name.into(),
            played,
            won,
        };
        let home = home_sections(
            HomeInput {
                matches: vec![],
                played: 8,
                won: 5,
                sports: vec![
                    sport("tennis", 2, 1),
                    sport("padel", 0, 0),
                    sport("football", 6, 4),
                ],
            },
            0,
        );
        assert_eq!(home.overall.win_percent, Some(63));
        assert_eq!(home.sports.len(), 2);
        assert_eq!(home.sports[0].sport, "football");
        assert_eq!(home.sports[0].stats.win_percent, Some(67));
        assert!(home.activity.is_empty() && home.upcoming.is_empty());
    }
}
