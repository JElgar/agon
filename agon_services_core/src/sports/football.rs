//! Football: its stored record types and `SportRecord` impl.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use serde_json::{Value, json};

use super::SportRecord;
use super::bests::{BestCount, any_positive, best_count, stat_of, top_hit_query};
use crate::dao::records::{BestFigureRecord, GenericSportStatsRecord};

/// Football's stored score: the `ScoreRecord::Football` variant. Its stored shape is
/// guarded by `agon_services_core/tests/football_score_record_roundtrip.rs`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FootballScoreRecord {
    /// Goal tally, keyed by side id. `#[serde(default)]` because this
    /// field didn't exist before the tally was embedded here — a record
    /// written in that gap has no `score` to fall back to, so it
    /// deserializes as an empty tally rather than 500ing.
    #[serde(default)]
    pub score: HashMap<String, u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goals: Option<Vec<FootballGoalEventRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cards: Option<Vec<FootballCardEventRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub substitutions: Option<Vec<FootballSubstitutionEventRecord>>,
    /// The most recent period marker seen, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<FootballPeriodRecord>,
    /// When each period marker was recorded, keyed by kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_times: Option<HashMap<FootballPeriodRecord, String>>,
    /// Every penalty-shootout kick recorded, in order taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub penalty_shootout: Option<Vec<FootballPenaltyShootoutKickRecord>>,
    /// Running shootout tally (kicks scored, not taken), keyed by side id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub penalty_shootout_score: Option<HashMap<String, u32>>,
}

/// Stored form of `agon_service::sports::football::FootballFormat`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FootballFormatRecord {
    pub half_length_minutes: u32,
    pub num_halves: u32,
    pub extra_time: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_time_half_length_minutes: Option<u32>,
    pub penalties: bool,
}

// ---- Football live events --------------------------------------------------

/// Stored form of `agon_service::sports::football::FootballLiveEvent`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FootballLiveEventRecord {
    Goal(FootballGoalEventRecord),
    Card(FootballCardEventRecord),
    Substitution(FootballSubstitutionEventRecord),
    Period(FootballPeriodEventRecord),
    PenaltyShootoutKick(FootballPenaltyShootoutKickRecord),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FootballGoalEventRecord {
    pub side_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scorer_player_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assist_player_id: Option<String>,
    pub own_goal: bool,
    pub penalty: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minute: Option<u32>,
    /// Stored form of `agon_service::sports::football::FootballGoalEvent::occurred_at`
    /// — RFC3339, same string convention as `LiveEventRecord::occurred_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FootballCardEventRecord {
    pub side_id: String,
    pub player_id: String,
    pub color: FootballCardColorRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minute: Option<u32>,
    /// Same convention as `FootballGoalEventRecord::occurred_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FootballCardColorRecord {
    Yellow,
    Red,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FootballSubstitutionEventRecord {
    pub side_id: String,
    pub player_in_id: String,
    pub player_out_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minute: Option<u32>,
    /// Same convention as `FootballGoalEventRecord::occurred_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FootballPeriodEventRecord {
    pub period: FootballPeriodRecord,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum FootballPeriodRecord {
    KickOff,
    HalfTime,
    SecondHalfKickOff,
    FullTime,
    ExtraTimeKickOff,
    ExtraTimeHalfTime,
    ExtraTimeSecondHalfKickOff,
    ExtraTimeFullTime,
    PenaltiesComplete,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FootballPenaltyShootoutKickRecord {
    pub side_id: String,
    pub scored: bool,
}

/// Lifetime football stats (`stats.football` on the user's profile): the
/// common counters plus goals/assists derived from every confirmed match's
/// goal log, and personal-best single-match figures.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FootballStatsRecord {
    #[serde(flatten)]
    pub common: GenericSportStatsRecord,
    // Sparse for the same reason as `CricketStatsRecord`'s counters — only
    // ever written once actually incremented.
    #[serde(default)]
    pub goals: u64,
    #[serde(default)]
    pub assists: u64,
    /// Most goals scored in a single match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_goals: Option<BestFigureRecord>,
    /// Most goals + assists combined in a single match — a more complete
    /// "best game" than assists alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_goal_contributions: Option<BestFigureRecord>,
}

/// A player's single-match football bests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FootballBestsRecord {
    /// Most goals in a match.
    pub goals: Option<BestCount>,
    /// Most goals plus assists in a match.
    pub goal_contributions: Option<BestCount>,
}

/// One match's football counters (see [`SportRecord::MatchStatsRecord`]),
/// for one player or summed for a side.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FootballMatchStatsRecord {
    #[serde(default)]
    pub goals: u64,
    #[serde(default)]
    pub assists: u64,
    /// `1` when the side conceded nothing. A player gets their side's, so a
    /// player total is the clean sheets they played in, and a side total
    /// is the clean sheets the side kept.
    #[serde(default)]
    pub clean_sheets: u64,
}

/// Football: the marker type its sport traits are implemented for.
pub struct Football;

impl SportRecord for Football {
    const LABEL: &'static str = "Football";

    type ScoreRecord = FootballScoreRecord;
    type FormatRecord = FootballFormatRecord;
    type LiveEventRecord = FootballLiveEventRecord;
    type StatsRecord = FootballStatsRecord;

    /// Counts this player's goals scored (own goals excluded) and assists
    /// across a confirmed football score's goal log. Bests are goals and
    /// goal contributions (goals + assists in this match) —
    /// not "assists" alone, since a single assist doesn't make as complete a
    /// "best game" record as the combined tally.
    fn contribution(
        rec: &FootballScoreRecord,
        player_ids: &[&str],
        _format: Option<&FootballFormatRecord>,
        match_id: &str,
    ) -> FootballStatsRecord {
        let is_theirs = |id: Option<&str>| id.is_some_and(|id| player_ids.contains(&id));
        let mut goals = 0;
        let mut assists = 0;
        for goal in rec.goals.iter().flatten() {
            if !goal.own_goal && is_theirs(goal.scorer_player_id.as_deref()) {
                goals += 1;
            }
            if is_theirs(goal.assist_player_id.as_deref()) {
                assists += 1;
            }
        }
        let best = |value: u64| {
            (value > 0).then(|| BestFigureRecord {
                value,
                match_id: match_id.to_string(),
            })
        };
        FootballStatsRecord {
            goals,
            assists,
            best_goals: best(goals),
            best_goal_contributions: best(goals + assists),
            ..FootballStatsRecord::default()
        }
    }

    type BestsRecord = FootballBestsRecord;

    fn best_queries(user_id: &str, from: Option<&str>, to: Option<&str>) -> Vec<Value> {
        vec![
            top_hit_query(
                user_id,
                "football",
                from,
                to,
                any_positive(&["stats.football.goals"]),
                json!([{ "stats.football.goals": "desc" }, { "match_id": "desc" }]),
            ),
            top_hit_query(
                user_id,
                "football",
                from,
                to,
                any_positive(&["stats.football.goals", "stats.football.assists"]),
                json!([{ "_script": {
                    "type": "number",
                    "order": "desc",
                    "script": { "lang": "painless", "source":
                        "doc['stats.football.goals'].value + doc['stats.football.assists'].value" }
                } }, { "match_id": "desc" }]),
            ),
        ]
    }

    fn parse_bests(responses: &[Value]) -> FootballBestsRecord {
        let nth = |i: usize| responses.get(i).unwrap_or(&Value::Null);
        FootballBestsRecord {
            goals: best_count(nth(0), |s| stat_of(s, "football", "goals")),
            goal_contributions: best_count(nth(1), |s| {
                stat_of(s, "football", "goals") + stat_of(s, "football", "assists")
            }),
        }
    }

    type MatchStatsRecord = FootballMatchStatsRecord;
    const MATCH_STATS_FIELDS: &'static [&'static str] = &["goals", "assists", "clean_sheets"];

    fn match_stats(
        c: &FootballStatsRecord,
        side: &FootballSideResultRecord,
    ) -> FootballMatchStatsRecord {
        FootballMatchStatsRecord {
            goals: c.goals,
            assists: c.assists,
            clean_sheets: u64::from(side.goals_against == 0),
        }
    }

    fn add_match_stats(totals: &mut FootballMatchStatsRecord, o: &FootballMatchStatsRecord) {
        totals.goals += o.goals;
        totals.assists += o.assists;
        totals.clean_sheets += o.clean_sheets;
    }

    /// A clean sheet is the side's, once, however many of its players
    /// shared it.
    fn side_match_stats(
        players: FootballMatchStatsRecord,
        side: &FootballSideResultRecord,
    ) -> FootballMatchStatsRecord {
        FootballMatchStatsRecord {
            clean_sheets: u64::from(side.goals_against == 0),
            ..players
        }
    }

    type SideResultRecord = FootballSideResultRecord;
    const SIDE_RESULT_FIELDS: &'static [&'static str] = &["goals_for", "goals_against"];

    fn side_result(score: &FootballScoreRecord, side_id: &str) -> FootballSideResultRecord {
        goals_for_and_against(&score.score, side_id)
    }

    fn add_side_result(totals: &mut FootballSideResultRecord, o: &FootballSideResultRecord) {
        totals.goals_for += o.goals_for;
        totals.goals_against += o.goals_against;
    }
}

/// A side's goals for and against from a goal tally keyed by side id
/// (against = every other side's goals).
fn goals_for_and_against(tally: &HashMap<String, u32>, side_id: &str) -> FootballSideResultRecord {
    let mut out = FootballSideResultRecord::default();
    for (id, goals) in tally {
        if id == side_id {
            out.goals_for += u64::from(*goals);
        } else {
            out.goals_against += u64::from(*goals);
        }
    }
    out
}

/// One side's football scoreline (see [`SportRecord::SideResultRecord`]),
/// from the goal tally, own goals included.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FootballSideResultRecord {
    #[serde(default)]
    pub goals_for: u64,
    #[serde(default)]
    pub goals_against: u64,
}

crate::personal_bests!(FootballStatsRecord {
    best_goals,
    best_goal_contributions
});

#[cfg(test)]
mod tests {
    use aws_sdk_dynamodb::types::AttributeValue;

    use super::*;
    use crate::dao::records::ScoreRecord;

    /// A `Football` score written in the brief window before the `score`
    /// tally field existed (just `goals`, no aggregate) deserializes to an
    /// empty tally rather than 500ing on a missing field.
    #[test]
    fn football_score_missing_tally_field_deserializes() {
        let score_av = AttributeValue::M(HashMap::from([
            ("type".to_string(), AttributeValue::S("football".into())),
            ("goals".to_string(), AttributeValue::L(vec![])),
        ]));
        let rec: ScoreRecord = serde_dynamo::from_attribute_value(score_av).unwrap();
        match rec {
            ScoreRecord::Football(rec) => assert!(rec.score.is_empty()),
            _ => panic!("expected football"),
        }
    }
}

#[cfg(test)]
mod bests_tests {
    use super::*;

    #[test]
    fn contributions_add_goals_and_assists() {
        let hit = json!({ "hits": { "hits": [{ "_source": {
            "match_id": "m7", "stats": { "football": { "goals": 1, "assists": 2 } }
        } }] } });
        let b = Football::parse_bests(&[Value::Null, hit]);
        assert_eq!(b.goals, None);
        assert_eq!(b.goal_contributions.unwrap().value, 3);
    }
}
