//! Cricket: its stored record types and `SportRecord` impl.

use serde::{Deserialize, Serialize};

use serde_json::{Value, json};

use super::SportRecord;
use super::bests::{
    BestCount, any_positive, best_count, match_id_of, stat_of, top_hit, top_hit_query,
};
use crate::dao::records::default_true;

/// Cricket's stored score: the `ScoreRecord::Cricket` variant. Its stored shape is
/// guarded by `agon_services_core/tests/cricket_score_record_roundtrip.rs`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketScoreRecord {
    pub innings: Vec<CricketScoreInningsRecord>,
    /// The current/most recent innings' recent-ball window — `None` once
    /// there isn't a "current" innings (between innings, or the match is
    /// over) or for a result with no ball-by-ball data behind it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent_deliveries: Option<Vec<CricketDeliveryRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_ball_context: Option<NextBallContextRecord>,
    /// True once the log's last innings has ended and no following one
    /// has started yet. `None` for a result with no live log behind it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaiting_next_innings: Option<bool>,
}

/// One innings' final totals, as stored on a match's confirmed/pending
/// `Score` — mirrors the API's `CricketScoreInnings`. `batting`/`bowling`/
/// `fall_of_wickets`/`extras` are `None` for a manually-entered result with
/// no per-player detail to hand over; populated when the result came from a
/// live-scored (or backfilled) match.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketScoreInningsRecord {
    pub batting_side_id: String,
    pub bowling_side_id: String,
    pub runs: u32,
    pub wickets: u32,
    pub overs: OversRecord,
    pub declared: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batting: Option<Vec<CricketBattingEntryRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bowling: Option<Vec<CricketBowlingEntryRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fall_of_wickets: Option<Vec<CricketFallOfWicketRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extras: Option<CricketExtrasRecord>,
}

/// Stored form of `agon_service::sports::cricket::CricketBattingEntry`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketBattingEntryRecord {
    pub player_id: String,
    pub runs: u32,
    pub balls_faced: u32,
    pub fours: u32,
    pub sixes: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissal: Option<CricketDismissalRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batting_position: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketDismissalRecord {
    pub kind: CricketDismissalKindRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bowler_player_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fielder_player_id: Option<String>,
}

/// Stored form of `agon_service::sports::cricket::CricketBowlingEntry`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketBowlingEntryRecord {
    pub player_id: String,
    pub overs: OversRecord,
    pub maidens: u32,
    pub runs_conceded: u32,
    pub wickets: u32,
    pub wides: u32,
    pub no_balls: u32,
}

/// Stored form of `agon_service::sports::cricket::CricketExtras`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketExtrasRecord {
    pub byes: u32,
    pub leg_byes: u32,
    pub wides: u32,
    pub no_balls: u32,
    pub penalty: u32,
}

/// Stored form of `agon_service::sports::cricket::CricketFallOfWicket`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketFallOfWicketRecord {
    pub wicket: u32,
    pub runs: u32,
    pub player_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overs: Option<OversRecord>,
}

/// A count of overs bowled/faced: whole overs plus balls into the current
/// over — mirrors `agon_service::sports::cricket::Overs`. Two integer
/// fields rather than a single float, which can't safely represent a ball
/// count that doesn't fit in one decimal digit.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OversRecord {
    pub overs: u32,
    pub balls: u32,
}

/// Stored form of `agon_service::sports::cricket::CricketFormat`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketFormatRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overs_per_innings: Option<u32>,
    pub innings_per_side: u32,
    pub balls_per_over: u32,
    pub no_ball_penalty_runs: u32,
    pub wide_penalty_runs: u32,
    /// `#[serde(default = "default_true")]` for records written before these
    /// two fields existed — the standard rule (extra ball) is the safe
    /// default for a match that never configured otherwise.
    #[serde(default = "default_true")]
    pub wide_is_extra_ball: bool,
    #[serde(default = "default_true")]
    pub no_ball_is_extra_ball: bool,
    pub free_hit_after_no_ball: bool,
}

// ---- Cricket live events ----------------------------------------------------

/// Stored form of `agon_service::sports::cricket::CricketLiveEvent`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CricketLiveEventRecord {
    Delivery(CricketDeliveryRecord),
    Retire(CricketRetireEventRecord),
    InningsStart(CricketInningsStartEventRecord),
    InningsEnd(CricketInningsEndEventRecord),
}

/// Stored form of `agon_service::sports::cricket::CricketDelivery` (reused verbatim as the
/// API's live delivery payload).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketDeliveryRecord {
    pub over: u32,
    pub ball: u32,
    pub bowler_player_id: String,
    pub striker_player_id: String,
    pub non_striker_player_id: String,
    pub runs_off_bat: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<CricketDeliveryExtraRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wicket: Option<CricketDeliveryWicketRecord>,
    /// Stored form of `agon_service::sports::cricket::CricketDelivery::occurred_at`
    /// — RFC3339, same string convention as `LiveEventRecord::occurred_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketDeliveryExtraRecord {
    pub kind: CricketExtraKindRecord,
    pub runs: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CricketExtraKindRecord {
    Wide,
    NoBall,
    Bye,
    LegBye,
    Penalty,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketDeliveryWicketRecord {
    pub kind: CricketDismissalKindRecord,
    pub dismissed_player_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bowler_player_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fielder_player_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CricketDismissalKindRecord {
    Bowled,
    Caught,
    LegBeforeWicket,
    RunOut,
    Stumped,
    HitWicket,
    RetiredOut,
    RetiredHurt,
}

/// Stored form of `agon_service::sports::cricket::NextBallContext`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NextBallContextRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub striker_player_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub non_striker_player_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bowler_player_id: Option<String>,
    pub over: u32,
    pub ball: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_over_bowler_player_id: Option<String>,
    pub runs_conceded_this_over: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketRetireEventRecord {
    pub batter_player_id: String,
    pub retired_out: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketInningsStartEventRecord {
    pub batting_side_id: String,
    pub bowling_side_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CricketInningsEndEventRecord {
    pub reason: InningsEndReasonRecord,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum InningsEndReasonRecord {
    AllOut,
    OversComplete,
    Declared,
    TargetReached,
}

/// Cricket: the marker type its sport traits are implemented for.
pub struct Cricket;

impl SportRecord for Cricket {
    const LABEL: &'static str = "Cricket";

    type ScoreRecord = CricketScoreRecord;
    type FormatRecord = CricketFormatRecord;
    type LiveEventRecord = CricketLiveEventRecord;

    type BestsRecord = CricketBestsRecord;

    fn best_queries(user_id: &str, from: Option<&str>, to: Option<&str>) -> Vec<Value> {
        vec![
            top_hit_query(
                user_id,
                "cricket",
                from,
                to,
                any_positive(&["stats.cricket.runs"]),
                json!([{ "stats.cricket.runs": "desc" }, { "match_id": "desc" }]),
            ),
            top_hit_query(
                user_id,
                "cricket",
                from,
                to,
                any_positive(&["stats.cricket.wickets"]),
                json!([
                    { "stats.cricket.wickets": "desc" },
                    { "stats.cricket.runs_conceded": "asc" },
                    { "match_id": "desc" }
                ]),
            ),
        ]
    }

    fn parse_bests(responses: &[Value]) -> CricketBestsRecord {
        let nth = |i: usize| responses.get(i).unwrap_or(&Value::Null);
        let bowling = top_hit(nth(1)).and_then(|src| {
            let wickets = stat_of(src, "cricket", "wickets");
            (wickets > 0).then(|| BestSpell {
                wickets,
                runs_conceded: stat_of(src, "cricket", "runs_conceded"),
                balls_bowled: stat_of(src, "cricket", "balls_bowled"),
                match_id: match_id_of(src),
            })
        });
        CricketBestsRecord {
            runs: best_count(nth(0), |s| stat_of(s, "cricket", "runs")),
            bowling,
        }
    }

    type MatchStatsRecord = CricketMatchStatsRecord;
    const MATCH_STATS_FIELDS: &'static [&'static str] = &[
        "runs",
        "wickets",
        "fours",
        "sixes",
        "balls_faced",
        "dismissals",
        "catches",
        "runs_conceded",
        "balls_bowled",
    ];

    /// Sums this player's batting (runs/fours/sixes/balls faced/dismissals),
    /// fielding (catches) and bowling (wickets/runs conceded/balls bowled)
    /// across every innings. A player can feature in more than one innings
    /// (e.g. a two-innings match), so these accumulate.
    fn match_stats(
        score: &CricketScoreRecord,
        player_ids: &[&str],
        format: Option<&CricketFormatRecord>,
        _side: &CricketSideResultRecord,
    ) -> CricketMatchStatsRecord {
        let balls_per_over = balls_per_over(format);
        let is_theirs = |id: &str| player_ids.contains(&id);

        let mut stats = CricketMatchStatsRecord::default();

        for inning in &score.innings {
            for entry in inning.batting.iter().flatten() {
                if is_theirs(&entry.player_id) {
                    stats.runs += entry.runs as u64;
                    stats.fours += entry.fours as u64;
                    stats.sixes += entry.sixes as u64;
                    stats.balls_faced += entry.balls_faced as u64;
                    if entry.dismissal.is_some() {
                        stats.dismissals += 1;
                    }
                }
                // Catches: this player credited as the fielder on *any* batter's
                // dismissal in the innings, regardless of which side they
                // batted for (a catch is a fielding contribution, not tied to
                // this player's own batting entry).
                if let Some(dismissal) = &entry.dismissal
                    && matches!(dismissal.kind, CricketDismissalKindRecord::Caught)
                    && dismissal
                        .fielder_player_id
                        .as_deref()
                        .is_some_and(is_theirs)
                {
                    stats.catches += 1;
                }
            }
            for entry in inning.bowling.iter().flatten() {
                if is_theirs(&entry.player_id) {
                    stats.wickets += entry.wickets as u64;
                    stats.runs_conceded += entry.runs_conceded as u64;
                    stats.balls_bowled +=
                        overs_to_balls(entry.overs.overs, entry.overs.balls, balls_per_over);
                }
            }
        }
        stats
    }

    fn add_match_stats(totals: &mut CricketMatchStatsRecord, o: &CricketMatchStatsRecord) {
        totals.runs += o.runs;
        totals.wickets += o.wickets;
        totals.fours += o.fours;
        totals.sixes += o.sixes;
        totals.balls_faced += o.balls_faced;
        totals.dismissals += o.dismissals;
        totals.catches += o.catches;
        totals.runs_conceded += o.runs_conceded;
        totals.balls_bowled += o.balls_bowled;
    }

    type SideResultRecord = CricketSideResultRecord;
    const SIDE_RESULT_FIELDS: &'static [&'static str] =
        &["runs_for", "wickets_lost", "runs_against", "wickets_taken"];

    /// Sums every innings the side batted in (runs for, wickets lost) and
    /// bowled in (runs against, wickets taken), extras included.
    fn side_result(score: &CricketScoreRecord, side_id: &str) -> CricketSideResultRecord {
        let mut out = CricketSideResultRecord::default();
        for innings in &score.innings {
            if innings.batting_side_id == side_id {
                out.runs_for += u64::from(innings.runs);
                out.wickets_lost += u64::from(innings.wickets);
            }
            if innings.bowling_side_id == side_id {
                out.runs_against += u64::from(innings.runs);
                out.wickets_taken += u64::from(innings.wickets);
            }
        }
        out
    }

    fn add_side_result(totals: &mut CricketSideResultRecord, o: &CricketSideResultRecord) {
        totals.runs_for += o.runs_for;
        totals.wickets_lost += o.wickets_lost;
        totals.runs_against += o.runs_against;
        totals.wickets_taken += o.wickets_taken;
    }
}

/// One side's cricket scoreline (see [`SportRecord::SideResultRecord`]),
/// from the innings totals.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CricketSideResultRecord {
    #[serde(default)]
    pub runs_for: u64,
    #[serde(default)]
    pub wickets_lost: u64,
    #[serde(default)]
    pub runs_against: u64,
    #[serde(default)]
    pub wickets_taken: u64,
}

/// A player's single-match cricket bests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CricketBestsRecord {
    /// Highest score in a match.
    pub runs: Option<BestCount>,
    /// Best bowling spell: most wickets, fewest runs on a tie.
    pub bowling: Option<BestSpell>,
}

/// A best bowling spell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BestSpell {
    pub wickets: u64,
    pub runs_conceded: u64,
    pub balls_bowled: u64,
    pub match_id: String,
}

/// One match's cricket counters (see [`SportRecord::MatchStatsRecord`]),
/// for one player or summed for a side.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CricketMatchStatsRecord {
    #[serde(default)]
    pub runs: u64,
    #[serde(default)]
    pub wickets: u64,
    #[serde(default)]
    pub fours: u64,
    #[serde(default)]
    pub sixes: u64,
    #[serde(default)]
    pub balls_faced: u64,
    /// Times out as a batter: the divisor for batting average.
    #[serde(default)]
    pub dismissals: u64,
    /// Catches credited to this player as fielder, whichever side was batting.
    #[serde(default)]
    pub catches: u64,
    #[serde(default)]
    pub runs_conceded: u64,
    /// Legal balls, counted in each match's own `balls_per_over`.
    #[serde(default)]
    pub balls_bowled: u64,
}

/// This match's legal deliveries per over — its own `CricketFormatRecord`'s,
/// or the standard 6 when it has no (cricket) format configured.
fn balls_per_over(format: Option<&CricketFormatRecord>) -> u32 {
    format.map_or(6, |f| f.balls_per_over)
}

/// Legal balls bowled, exact — uses this match's own `balls_per_over` (from
/// its `CricketFormatRecord`, or the standard 6 if unconfigured), not an
/// assumed one, so a 5-ball-over match (e.g. The Hundred) contributes its
/// true ball count rather than a slightly-off one.
fn overs_to_balls(overs: u32, balls: u32, balls_per_over: u32) -> u64 {
    overs as u64 * balls_per_over as u64 + balls as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_stats_count_batting_fielding_and_bowling() {
        let entry =
            |player: &str, runs, balls_faced, fours, sixes, dismissal| CricketBattingEntryRecord {
                player_id: player.into(),
                runs,
                balls_faced,
                fours,
                sixes,
                dismissal,
                batting_position: None,
            };
        let dismissal = |kind, fielder: Option<&str>| {
            Some(CricketDismissalRecord {
                kind,
                bowler_player_id: None,
                fielder_player_id: fielder.map(Into::into),
            })
        };
        let innings =
            |batting_side: &str, bowling_side: &str, batting, bowling| CricketScoreInningsRecord {
                batting_side_id: batting_side.into(),
                bowling_side_id: bowling_side.into(),
                runs: 0,
                wickets: 0,
                overs: OversRecord {
                    overs: 20,
                    balls: 0,
                },
                declared: false,
                batting: Some(batting),
                bowling,
                extras: None,
                fall_of_wickets: None,
            };
        let score = CricketScoreRecord {
            innings: vec![
                innings(
                    "a",
                    "b",
                    vec![entry(
                        "p1",
                        50,
                        40,
                        4,
                        2,
                        dismissal(CricketDismissalKindRecord::Bowled, None),
                    )],
                    None,
                ),
                innings(
                    "b",
                    "a",
                    vec![entry(
                        "p2",
                        10,
                        15,
                        1,
                        0,
                        dismissal(CricketDismissalKindRecord::Caught, Some("p1")),
                    )],
                    Some(vec![CricketBowlingEntryRecord {
                        player_id: "p1".into(),
                        overs: OversRecord { overs: 8, balls: 4 },
                        maidens: 0,
                        runs_conceded: 25,
                        wickets: 3,
                        wides: 0,
                        no_balls: 0,
                    }]),
                ),
            ],
            recent_deliveries: None,
            next_ball_context: None,
            awaiting_next_innings: None,
        };

        let side = Cricket::side_result(&score, "a");
        assert_eq!(
            Cricket::match_stats(&score, &["p1"], None, &side),
            CricketMatchStatsRecord {
                runs: 50,
                wickets: 3,
                fours: 4,
                sixes: 2,
                balls_faced: 40,
                dismissals: 1,
                catches: 1,
                runs_conceded: 25,
                balls_bowled: 52,
            }
        );
    }

    /// The whole point of threading a match's real `balls_per_over` through
    /// instead of assuming 6: a 5-ball-over spell (The Hundred) must convert
    /// to its true ball count, not one that's off by however many overs it
    /// ran.
    #[test]
    fn overs_to_balls_respects_a_non_standard_balls_per_over() {
        // 3 overs + 4 balls at 5 balls/over = 19 balls, not 3*6+4 = 22.
        assert_eq!(overs_to_balls(3, 4, 5), 19);
        // The standard case still works as before.
        assert_eq!(overs_to_balls(8, 4, 6), 52);
    }
}

#[cfg(test)]
mod bests_tests {
    use super::*;

    fn hit(stats: Value) -> Value {
        json!({ "hits": { "hits": [{ "_source": { "match_id": "m7", "stats": { "cricket": stats } } }] } })
    }

    #[test]
    fn bests_read_the_top_hit_of_each_search() {
        let runs = hit(json!({ "runs": 54 }));
        let spell = hit(json!({ "wickets": 4, "runs_conceded": 18, "balls_bowled": 24 }));
        let b = Cricket::parse_bests(&[runs, spell]);
        assert_eq!(
            b.runs,
            Some(BestCount {
                value: 54,
                match_id: "m7".into()
            })
        );
        assert_eq!(
            b.bowling,
            Some(BestSpell {
                wickets: 4,
                runs_conceded: 18,
                balls_bowled: 24,
                match_id: "m7".into()
            })
        );
    }

    #[test]
    fn no_hits_means_no_bests() {
        let none = json!({ "hits": { "hits": [] } });
        assert_eq!(
            Cricket::parse_bests(&[none.clone(), none]),
            CricketBestsRecord::default()
        );
        assert_eq!(Cricket::parse_bests(&[]), CricketBestsRecord::default());
    }
}
