use chrono::{DateTime, TimeZone, Utc};
use poem_openapi::types::ToJSON;

use super::*;
use crate::live_score::LiveEventInput;
use crate::mapping::{
    live_event_input_to_record, live_event_payload_from_record, match_format_from_record,
    match_format_to_record, parse_ts,
};
use crate::match_format::MatchFormat;
use agon_core::cricket::RECENT_DELIVERIES_LIMIT;

fn ts(seconds: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(1_700_000_000 + seconds, 0).unwrap()
}

fn ball(bowler: &str, striker: &str, non_striker: &str, runs: u32) -> CricketDelivery {
    CricketDelivery {
        over: 0,
        ball: 1,
        bowler_player_id: bowler.into(),
        striker_player_id: striker.into(),
        non_striker_player_id: non_striker.into(),
        runs_off_bat: runs,
        extra: None,
        wicket: None,
        occurred_at: None,
    }
}

/// Most tests only care about the fold's result, not real timestamps —
/// this pairs each event with a synthetic, strictly increasing one so
/// `from_events` (which wants a timestamp — see
/// `Sport::apply_event`) has something to thread through.
fn score(events: &[CricketLiveEvent]) -> CricketScore {
    let timed: Vec<_> = events
        .iter()
        .enumerate()
        .map(|(i, e)| (ts(i as i64), e.clone()))
        .collect();
    Cricket::from_events(&timed, None, &[])
}

#[test]
fn deliveries_are_stamped_with_occurred_at_from_the_envelope() {
    let events = vec![
        (
            ts(0),
            CricketLiveEvent::InningsStart(CricketInningsStartEvent {
                batting_side_id: "warriors".into(),
                bowling_side_id: "mill_lane".into(),
            }),
        ),
        (
            ts(1),
            CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 4)),
        ),
    ];

    let d = Cricket::from_events(&events, None, &[]);

    assert_eq!(
        d.recent_deliveries.as_ref().unwrap()[0].occurred_at,
        Some(ts(1))
    );
}

#[test]
fn tracks_runs_wickets_overs_and_cards_per_innings() {
    let events = vec![
        CricketLiveEvent::InningsStart(CricketInningsStartEvent {
            batting_side_id: "warriors".into(),
            bowling_side_id: "mill_lane".into(),
        }),
        CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 4)),
        CricketLiveEvent::Delivery(CricketDelivery {
            wicket: Some(CricketDeliveryWicket {
                kind: CricketDismissalKind::Bowled,
                dismissed_player_id: "sharma".into(),
                bowler_player_id: Some("patel".into()),
                fielder_player_id: None,
            }),
            ..ball("patel", "sharma", "verma", 0)
        }),
    ];

    let d = score(&events);
    assert_eq!(d.innings.len(), 1);
    assert_eq!(d.innings[0].runs, 4);
    assert_eq!(d.innings[0].wickets, 1);
    assert_eq!(d.innings[0].overs, Overs { overs: 0, balls: 2 });
    assert_eq!(d.awaiting_next_innings, Some(false));

    let sharma = d.innings[0]
        .batting
        .as_ref()
        .unwrap()
        .iter()
        .find(|b| b.player_id == "sharma")
        .unwrap();
    assert_eq!(sharma.runs, 4);
    assert!(matches!(
        sharma.dismissal.as_ref().map(|w| &w.kind),
        Some(CricketDismissalKind::Bowled)
    ));

    let patel = d.innings[0]
        .bowling
        .as_ref()
        .unwrap()
        .iter()
        .find(|b| b.player_id == "patel")
        .unwrap();
    assert_eq!(patel.runs_conceded, 4);
    assert_eq!(patel.wickets, 1);
}

#[test]
fn a_wicketless_over_is_a_maiden() {
    let mut events = vec![CricketLiveEvent::InningsStart(CricketInningsStartEvent {
        batting_side_id: "warriors".into(),
        bowling_side_id: "mill_lane".into(),
    })];
    for _ in 0..6 {
        events.push(CricketLiveEvent::Delivery(ball(
            "patel", "sharma", "verma", 0,
        )));
    }
    let d = score(&events);
    let patel = d.innings[0]
        .bowling
        .as_ref()
        .unwrap()
        .iter()
        .find(|b| b.player_id == "patel")
        .unwrap();
    assert_eq!(patel.maidens, 1);
    assert_eq!(patel.overs, Overs { overs: 1, balls: 0 });
}

#[test]
fn a_single_run_breaks_the_maiden() {
    let mut events = vec![CricketLiveEvent::InningsStart(CricketInningsStartEvent {
        batting_side_id: "warriors".into(),
        bowling_side_id: "mill_lane".into(),
    })];
    events.push(CricketLiveEvent::Delivery(ball(
        "patel", "sharma", "verma", 1,
    )));
    for _ in 0..5 {
        events.push(CricketLiveEvent::Delivery(ball(
            "patel", "verma", "sharma", 0,
        )));
    }
    let d = score(&events);
    let patel = d.innings[0]
        .bowling
        .as_ref()
        .unwrap()
        .iter()
        .find(|b| b.player_id == "patel")
        .unwrap();
    assert_eq!(patel.maidens, 0);
}

#[test]
fn recent_deliveries_is_capped_and_cleared_between_innings() {
    let mut events = vec![CricketLiveEvent::InningsStart(CricketInningsStartEvent {
        batting_side_id: "warriors".into(),
        bowling_side_id: "mill_lane".into(),
    })];
    for _ in 0..(RECENT_DELIVERIES_LIMIT + 5) {
        events.push(CricketLiveEvent::Delivery(ball(
            "patel", "sharma", "verma", 1,
        )));
    }
    let d = score(&events);
    assert_eq!(
        d.recent_deliveries.as_ref().map(Vec::len),
        Some(RECENT_DELIVERIES_LIMIT)
    );
    assert_eq!(d.innings[0].runs, RECENT_DELIVERIES_LIMIT as u32 + 5);

    events.push(CricketLiveEvent::InningsEnd(CricketInningsEndEvent {
        reason: InningsEndReason::Declared,
    }));
    let d = score(&events);
    assert!(d.recent_deliveries.is_none());
    assert!(d.next_ball_context.is_none());
    assert_eq!(d.awaiting_next_innings, Some(true));
}

#[test]
fn next_ball_context_rotates_strike_on_odd_runs_and_over_boundary() {
    let events = vec![
        CricketLiveEvent::InningsStart(CricketInningsStartEvent {
            batting_side_id: "warriors".into(),
            bowling_side_id: "mill_lane".into(),
        }),
        CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 1)),
    ];
    let ctx = score(&events).inner.next_ball_context.unwrap();
    assert_eq!(ctx.striker_player_id.as_deref(), Some("verma"));
    assert_eq!(ctx.non_striker_player_id.as_deref(), Some("sharma"));
    assert_eq!(ctx.bowler_player_id.as_deref(), Some("patel"));
    assert_eq!(ctx.ball, 2);
    assert_eq!(ctx.over, 0);

    let mut all_events = events;
    for _ in 0..5 {
        all_events.push(CricketLiveEvent::Delivery(ball(
            "patel", "verma", "sharma", 0,
        )));
    }
    let ctx = score(&all_events).inner.next_ball_context.unwrap();
    assert_eq!(
        ctx.over, 1,
        "over completes after 6 legal balls (with the standard 6-ball-over default)"
    );
    assert_eq!(ctx.ball, 1);
    assert_eq!(
        ctx.previous_over_bowler_player_id.as_deref(),
        Some("patel"),
        "the over's bowler can't be picked again for the next one"
    );
    assert!(
        ctx.bowler_player_id.is_none(),
        "a new bowler must be picked for the next over"
    );
}

#[test]
fn a_wicket_vacates_the_dismissed_batters_slot() {
    let events = vec![
        CricketLiveEvent::InningsStart(CricketInningsStartEvent {
            batting_side_id: "warriors".into(),
            bowling_side_id: "mill_lane".into(),
        }),
        CricketLiveEvent::Delivery(CricketDelivery {
            wicket: Some(CricketDeliveryWicket {
                kind: CricketDismissalKind::Bowled,
                dismissed_player_id: "sharma".into(),
                bowler_player_id: Some("patel".into()),
                fielder_player_id: None,
            }),
            ..ball("patel", "sharma", "verma", 0)
        }),
    ];
    let ctx = score(&events).inner.next_ball_context.unwrap();
    assert!(ctx.striker_player_id.is_none());
    assert_eq!(ctx.non_striker_player_id.as_deref(), Some("verma"));
}

#[test]
fn retiring_hurt_lets_the_same_batter_resume_without_a_wicket() {
    let events = vec![
        CricketLiveEvent::InningsStart(CricketInningsStartEvent {
            batting_side_id: "warriors".into(),
            bowling_side_id: "mill_lane".into(),
        }),
        CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 4)),
        CricketLiveEvent::Retire(CricketRetireEvent {
            batter_player_id: "sharma".into(),
            retired_out: false,
        }),
        // Sharma comes back and faces another ball — same player_id, no
        // extra event needed for the "resume" side of things.
        CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 1)),
    ];

    let d = score(&events);
    assert_eq!(d.innings.len(), 1);
    assert_eq!(
        d.innings[0].wickets, 0,
        "retiring hurt must not count as a wicket"
    );
    let sharma = d.innings[0]
        .batting
        .as_ref()
        .unwrap()
        .iter()
        .find(|b| b.player_id == "sharma")
        .unwrap();
    assert_eq!(
        sharma.runs, 5,
        "runs from before and after the retirement both count"
    );
    assert!(matches!(
        sharma.dismissal.as_ref().map(|w| &w.kind),
        Some(CricketDismissalKind::RetiredHurt)
    ));
    assert_eq!(
        d.awaiting_next_innings,
        Some(false),
        "the innings is still open (no InningsEnd), so we're not \"awaiting\" the next one"
    );
}

#[test]
fn retiring_out_counts_as_a_wicket() {
    let events = vec![
        CricketLiveEvent::InningsStart(CricketInningsStartEvent {
            batting_side_id: "warriors".into(),
            bowling_side_id: "mill_lane".into(),
        }),
        CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 2)),
        CricketLiveEvent::Retire(CricketRetireEvent {
            batter_player_id: "sharma".into(),
            retired_out: true,
        }),
    ];

    let d = score(&events);
    assert_eq!(d.innings[0].wickets, 1);
    assert_eq!(d.innings[0].fall_of_wickets.as_ref().unwrap().len(), 1);
    assert_eq!(
        d.innings[0].fall_of_wickets.as_ref().unwrap()[0].player_id,
        "sharma"
    );
}

#[test]
fn innings_end_and_start_split_totals_by_inferred_index_not_a_stored_field() {
    let events = vec![
        CricketLiveEvent::InningsStart(CricketInningsStartEvent {
            batting_side_id: "warriors".into(),
            bowling_side_id: "mill_lane".into(),
        }),
        CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 4)),
        CricketLiveEvent::InningsEnd(CricketInningsEndEvent {
            reason: InningsEndReason::Declared,
        }),
        CricketLiveEvent::InningsStart(CricketInningsStartEvent {
            batting_side_id: "mill_lane".into(),
            bowling_side_id: "warriors".into(),
        }),
        CricketLiveEvent::Delivery(ball("sharma", "cole", "adeyemi", 1)),
    ];

    let d = score(&events);
    assert_eq!(d.innings.len(), 2);
    assert_eq!(d.innings[0].batting_side_id, "warriors");
    assert_eq!(d.innings[0].runs, 4);
    assert!(d.innings[0].declared);
    assert_eq!(d.innings[1].batting_side_id, "mill_lane");
    assert_eq!(d.innings[1].runs, 1);
    assert_eq!(d.awaiting_next_innings, Some(false));
}

#[test]
fn deleting_a_wrongly_placed_innings_end_re_flows_events_into_the_earlier_innings() {
    // A scorer wrongly taps "end innings" after one ball and deletes that
    // event (DELETE /matches/:id/live/events/:seq) rather than voiding
    // it — from a full refold's point of view that's indistinguishable
    // from it never having been recorded: the deleted event is just
    // absent from the list it's given.
    let events = vec![
        CricketLiveEvent::InningsStart(CricketInningsStartEvent {
            batting_side_id: "warriors".into(),
            bowling_side_id: "mill_lane".into(),
        }),
        CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 4)),
        // The wrongly-placed InningsEnd has already been deleted, so it
        // never appears here at all.
        CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 2)),
    ];

    let d = score(&events);
    assert_eq!(
        d.innings.len(),
        1,
        "the deleted end must not have split the log into two innings"
    );
    assert_eq!(d.innings[0].runs, 6);
    assert_eq!(d.awaiting_next_innings, Some(false));
}

#[test]
fn incremental_and_full_fold_agree() {
    let events = vec![
        CricketLiveEvent::InningsStart(CricketInningsStartEvent {
            batting_side_id: "warriors".into(),
            bowling_side_id: "mill_lane".into(),
        }),
        CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 4)),
        CricketLiveEvent::Delivery(ball("patel", "sharma", "verma", 1)),
        CricketLiveEvent::Delivery(CricketDelivery {
            wicket: Some(CricketDeliveryWicket {
                kind: CricketDismissalKind::Caught,
                dismissed_player_id: "verma".into(),
                bowler_player_id: Some("patel".into()),
                fielder_player_id: Some("khan".into()),
            }),
            ..ball("patel", "verma", "sharma", 0)
        }),
    ];
    let events: Vec<_> = events
        .into_iter()
        .enumerate()
        .map(|(i, e)| (ts(i as i64), e))
        .collect();

    let full = Cricket::from_events(&events, None, &[]);

    // Apply the same events one at a time, incrementally, and check the
    // final state matches the full fold exactly.
    let mut incremental = Cricket::new_score(&[]);
    for (occurred_at, event) in &events {
        Cricket::apply_event(&mut incremental, *occurred_at, event, None);
    }

    assert_eq!(incremental.innings.len(), full.innings.len());
    assert_eq!(incremental.innings[0].runs, full.innings[0].runs);
    assert_eq!(incremental.innings[0].wickets, full.innings[0].wickets);
    assert_eq!(
        incremental.innings[0].batting.as_ref().unwrap().len(),
        full.innings[0].batting.as_ref().unwrap().len()
    );
    assert_eq!(
        incremental.innings[0].bowling.as_ref().unwrap().len(),
        full.innings[0].bowling.as_ref().unwrap().len()
    );
}

/// Round-tripping through the DAO mirror must reproduce the same wire
/// JSON as the original — the property that actually matters here, since
/// a mapping bug is a value silently changing shape or going missing.
#[test]
fn cricket_live_event_round_trips_through_dao_mirror() {
    let events = vec![
        CricketLiveEvent::Delivery(CricketDelivery {
            over: 4,
            ball: 3,
            bowler_player_id: "patel".into(),
            striker_player_id: "sharma".into(),
            non_striker_player_id: "verma".into(),
            runs_off_bat: 0,
            extra: Some(CricketDeliveryExtra {
                kind: CricketExtraKind::Wide,
                runs: 1,
            }),
            wicket: Some(CricketDeliveryWicket {
                kind: CricketDismissalKind::Caught,
                dismissed_player_id: "sharma".into(),
                bowler_player_id: Some("patel".into()),
                fielder_player_id: Some("cole".into()),
            }),
            occurred_at: Some(parse_ts("2024-05-01T20:04:03.000Z")),
        }),
        CricketLiveEvent::Retire(CricketRetireEvent {
            batter_player_id: "sharma".into(),
            retired_out: false,
        }),
        CricketLiveEvent::InningsStart(CricketInningsStartEvent {
            batting_side_id: "warriors".into(),
            bowling_side_id: "mill_lane".into(),
        }),
        CricketLiveEvent::InningsEnd(CricketInningsEndEvent {
            reason: InningsEndReason::Declared,
        }),
    ];

    for event in events {
        let input = LiveEventInput::Cricket(event);
        let original_json = input.to_json();
        let round_tripped = live_event_payload_from_record(&live_event_input_to_record(&input));
        assert_eq!(original_json, round_tripped.to_json());
    }
}

#[test]
fn cricket_format_round_trips_through_dao_mirror() {
    let format = MatchFormat::Cricket(CricketFormat {
        overs_per_innings: None,
        innings_per_side: 2,
        balls_per_over: 6,
        no_ball_penalty_runs: 2,
        wide_penalty_runs: 1,
        wide_is_extra_ball: true,
        no_ball_is_extra_ball: false,
        free_hit_after_no_ball: false,
    });
    let original_json = format.to_json();
    let round_tripped = match_format_from_record(&match_format_to_record(&format));
    assert_eq!(original_json, round_tripped.to_json());
}

#[test]
fn cricket_score_round_trips_through_dao_mirror() {
    use crate::models::Score;

    let scores = vec![
        // A manually-entered cricket result: totals only, no per-player detail.
        Score::Cricket(CricketScore {
            inner: scoring::CricketScore {
                innings: vec![
                    CricketScoreInnings {
                        batting_side_id: "warriors".into(),
                        bowling_side_id: "mill_lane".into(),
                        runs: 180,
                        wickets: 6,
                        overs: Overs {
                            overs: 20,
                            balls: 0,
                        },
                        declared: false,
                        batting: None,
                        bowling: None,
                        fall_of_wickets: None,
                        extras: None,
                    },
                    CricketScoreInnings {
                        batting_side_id: "mill_lane".into(),
                        bowling_side_id: "warriors".into(),
                        runs: 165,
                        wickets: 10,
                        overs: Overs {
                            overs: 19,
                            balls: 3,
                        },
                        declared: false,
                        batting: None,
                        bowling: None,
                        fall_of_wickets: None,
                        extras: None,
                    },
                ],
                recent_deliveries: None,
                next_ball_context: None,
                awaiting_next_innings: None,
            },
            players: HashMap::new(),
        }),
        // A live-scored cricket result: full per-player detail.
        Score::Cricket(CricketScore {
            inner: scoring::CricketScore {
                innings: vec![CricketScoreInnings {
                    batting_side_id: "warriors".into(),
                    bowling_side_id: "mill_lane".into(),
                    runs: 45,
                    wickets: 1,
                    overs: Overs { overs: 8, balls: 2 },
                    declared: false,
                    batting: Some(vec![CricketBattingEntry {
                        player_id: "player_1".into(),
                        runs: 30,
                        balls_faced: 20,
                        fours: 4,
                        sixes: 1,
                        dismissal: Some(CricketDismissal {
                            kind: CricketDismissalKind::Caught,
                            bowler_player_id: Some("player_5".into()),
                            fielder_player_id: Some("player_6".into()),
                        }),
                        batting_position: Some(1),
                    }]),
                    bowling: Some(vec![CricketBowlingEntry {
                        player_id: "player_5".into(),
                        overs: Overs { overs: 4, balls: 0 },
                        maidens: 1,
                        runs_conceded: 20,
                        wickets: 1,
                        wides: 0,
                        no_balls: 0,
                    }]),
                    fall_of_wickets: Some(vec![CricketFallOfWicket {
                        wicket: 1,
                        runs: 30,
                        player_id: "player_1".into(),
                        overs: Some(Overs { overs: 7, balls: 4 }),
                    }]),
                    extras: Some(CricketExtras {
                        byes: 1,
                        leg_byes: 2,
                        wides: 3,
                        no_balls: 0,
                        penalty: 0,
                    }),
                }],
                recent_deliveries: Some(vec![CricketDelivery {
                    over: 8,
                    ball: 3,
                    bowler_player_id: "player_5".into(),
                    striker_player_id: "player_1".into(),
                    non_striker_player_id: "player_2".into(),
                    runs_off_bat: 1,
                    extra: None,
                    wicket: None,
                    occurred_at: Some(parse_ts("2024-05-01T20:08:03.000Z")),
                }]),
                next_ball_context: Some(NextBallContext {
                    striker_player_id: Some("player_2".into()),
                    non_striker_player_id: Some("player_1".into()),
                    bowler_player_id: Some("player_5".into()),
                    over: 8,
                    ball: 4,
                    previous_over_bowler_player_id: None,
                    runs_conceded_this_over: 1,
                }),
                awaiting_next_innings: Some(false),
            },
            players: HashMap::new(),
        }),
    ];

    for score in scores {
        let original_json = score.to_json();
        let round_tripped =
            crate::mapping::score_from_record(&crate::mapping::score_to_record(&score));
        assert_eq!(original_json, round_tripped.to_json());
    }
}
