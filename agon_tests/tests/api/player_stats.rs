use crate::support::assertions::eventually;
use crate::support::auth::new_user;
use crate::support::matches::{
    accept_match_invitation, grant_side_admin, match_between, player_id_for_user, side_id_for_user,
    simple_score,
};
use crate::support::stats::assert_matches_played_reaches;
use agon_client::ApiCall;
use agon_client::Client;
use agon_client::models;

// ---------------------------------------------------------------------------
// Sport-specific lifetime stats (cricket/football box-score counters, best
// figures, draws)
// ---------------------------------------------------------------------------
//
// `accepting_a_normal_invite_updates_feed_and_stats`/
// `accepting_a_link_invite_updates_feed_and_stats` above already cover the
// core matches_played/win_percentage path for a simple (tennis) score. These
// cover what's specific to this feature: cricket/football's per-player box
// score counters, derived rates, personal-best figures (including that they
// only ever ratchet up), and draws.

/// A cricket match's confirmed score credits every batting/bowling/fielding
/// counter, the derived rates, and both best-figures — all from one
/// scorecard, so a single reconcile is enough to exercise the full
/// `CricketPlayerStats` shape.
#[tokio::test]
async fn cricket_stats_track_batting_bowling_fielding_and_derived_rates() {
    let (owner_config, owner) = new_user().await;
    let (opponent_config, opponent) = new_user().await;

    let mut input = match_between(
        "Cricket Match",
        &[&owner.profile.id],
        &[&opponent.profile.id],
    );
    input.match_type = models::MatchType::Cricket;
    let created = owner_config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    accept_match_invitation(&opponent_config, &created.id).await;

    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = side_id_for_user(&created, &opponent.profile.id);
    let owner_pid = player_id_for_user(&created, &owner.profile.id);
    let opponent_pid = player_id_for_user(&created, &opponent.profile.id);

    // Innings 1: owner's side bats. Owner scores a half-century (4 fours, 2
    // sixes, 40 balls) and is bowled out.
    let mut innings1 = models::CricketScoreInnings {
        batting_side_id: side_a.clone(),
        bowling_side_id: side_b.clone(),
        runs: 140,
        wickets: 4,
        overs: models::Overs {
            overs: 20,
            balls: 0,
        },
        declared: false,
        batting: None,
        bowling: None,
        fall_of_wickets: None,
        extras: None,
    };
    let mut owner_batting = models::CricketBattingEntry {
        player_id: owner_pid.clone(),
        runs: 50,
        balls_faced: 40,
        fours: 4,
        sixes: 2,
        dismissal: None,
        batting_position: None,
    };
    owner_batting.dismissal = Some(models::CricketDismissal {
        kind: models::CricketDismissalKind::Bowled,
        bowler_player_id: None,
        fielder_player_id: None,
    });
    innings1.batting = Some(vec![owner_batting]);

    // Innings 2: opponent's side bats, owner bowls and fields. Owner takes 3
    // wickets for 25 off 8.4 overs, plus a catch off a wicket bowled by
    // someone else (a catch credits the fielder regardless of who bowled it).
    let mut innings2 = models::CricketScoreInnings {
        batting_side_id: side_b.clone(),
        bowling_side_id: side_a.clone(),
        runs: 100,
        wickets: 5,
        overs: models::Overs {
            overs: 20,
            balls: 0,
        },
        declared: false,
        batting: None,
        bowling: None,
        fall_of_wickets: None,
        extras: None,
    };
    innings2.bowling = Some(vec![models::CricketBowlingEntry {
        player_id: owner_pid.clone(),
        overs: models::Overs { overs: 8, balls: 4 },
        maidens: 0,
        runs_conceded: 25,
        wickets: 3,
        wides: 0,
        no_balls: 0,
    }]);
    let mut opponent_batting = models::CricketBattingEntry {
        player_id: opponent_pid.clone(),
        runs: 10,
        balls_faced: 15,
        fours: 1,
        sixes: 0,
        dismissal: None,
        batting_position: None,
    };
    let mut caught_by_owner = models::CricketDismissal {
        kind: models::CricketDismissalKind::Caught,
        bowler_player_id: None,
        fielder_player_id: None,
    };
    caught_by_owner.fielder_player_id = Some(owner_pid.clone());
    opponent_batting.dismissal = Some(caught_by_owner);
    innings2.batting = Some(vec![opponent_batting]);

    let cricket_score = models::Score::CricketScore(models::ScoreCricketScore {
        type_: models::ScoreCricketScoreType::Cricket,
        innings: vec![innings1, innings2],
        recent_deliveries: None,
        next_ball_context: None,
        awaiting_next_innings: None,
        players: std::collections::HashMap::new(),
    });

    grant_side_admin(&owner_config, &created.id, &side_b, &opponent.profile.id).await;
    let updated = opponent_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(cricket_score),
                winner_side_id: Some(side_a.clone()),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("patch cricket score");
    let submission_id = updated
        .pending_score
        .expect("pending score after patch")
        .submission_id;
    owner_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm cricket score");

    // The worker commits the counters first, then writes each personal best
    // separately. Assert against the snapshot that contains both records.
    let cricket = eventually("owner's batting and bowling records", || async {
        let stats = owner_config
            .api()
            .get_current_user()
            .result()
            .await
            .expect("get me")
            .profile
            .stats;
        stats
            .cricket
            .filter(|s| s.matches_played == 1 && s.best_runs.is_some() && s.best_bowling.is_some())
    })
    .await;

    assert_eq!(cricket.matches_played, 1);
    assert_eq!(cricket.wins, 1);
    assert_eq!(cricket.draws, 0);
    assert_eq!(cricket.losses, 0);

    assert_eq!(cricket.runs, 50, "batting runs");
    assert_eq!(cricket.fours, 4);
    assert_eq!(cricket.sixes, 2);
    assert_eq!(cricket.balls_faced, 40);
    assert_eq!(cricket.dismissals, 1, "out once, in innings 1");
    assert_eq!(cricket.catches, 1, "the catch taken in innings 2");

    assert_eq!(cricket.wickets, 3, "bowling wickets");
    assert_eq!(cricket.runs_conceded, 25);
    assert_eq!(cricket.overs_bowled.overs, 8);
    assert_eq!(cricket.overs_bowled.balls, 4);

    assert_eq!(cricket.strike_rate, Some(125.0), "50 runs off 40 balls");
    assert_eq!(cricket.batting_average, Some(50.0), "50 runs, 1 dismissal");
    let economy = cricket
        .economy
        .expect("economy computed with balls bowled > 0");
    assert!(
        (economy - 2.884_615).abs() < 0.01,
        "25 runs off 52 balls (8.667 overs) ~= 2.88 economy, got {economy}"
    );

    let best_runs = cricket.best_runs.expect("best runs recorded");
    assert_eq!(best_runs.value, 50);
    assert_eq!(best_runs.match_id, created.id);

    let best_bowling = cricket.best_bowling.expect("best bowling recorded");
    assert_eq!(best_bowling.wickets, 3);
    assert_eq!(best_bowling.runs_conceded, 25);
    assert_eq!(best_bowling.overs.overs, 8);
    assert_eq!(best_bowling.overs.balls, 4);
    assert_eq!(best_bowling.match_id, created.id);
}

/// `best_bowling` only ever ratchets up: a worse spell in a later match must
/// not overwrite an existing record, and a better one must — while the
/// career `wickets` total keeps accumulating regardless either way. This is
/// the behavior `Dao::update_best_figures` exists for, so it's worth
/// covering across more than one match rather than just a single snapshot.
#[tokio::test]
async fn best_bowling_figures_only_ratchet_up_across_matches() {
    let (bowler_config, bowler) = new_user().await;

    // Match 1: 3/25 off 8.4 overs — the first record.
    let first = play_cricket_bowling_match(
        &bowler_config,
        &bowler.profile.id,
        3,
        25,
        models::Overs { overs: 8, balls: 4 },
    )
    .await;
    let cricket = bowling_stats_after(&bowler_config, 1, &first).await;
    let best = cricket.best_bowling.expect("best bowling after match 1");
    assert_eq!(
        (
            best.wickets,
            best.runs_conceded,
            best.overs.overs,
            best.overs.balls
        ),
        (3, 25, 8, 4)
    );

    // Match 2: a WORSE spell (1/40) must not overwrite the record, even
    // though the career wickets total still accumulates.
    play_cricket_bowling_match(
        &bowler_config,
        &bowler.profile.id,
        1,
        40,
        models::Overs {
            overs: 10,
            balls: 0,
        },
    )
    .await;
    let cricket = bowling_stats_after(&bowler_config, 2, &first).await;
    let best = cricket.best_bowling.expect("best bowling still set");
    assert_eq!(
        (
            best.wickets,
            best.runs_conceded,
            best.overs.overs,
            best.overs.balls
        ),
        (3, 25, 8, 4),
        "a worse spell must not overwrite the existing record"
    );
    assert_eq!(
        cricket.wickets, 4,
        "career wickets keep accumulating: 3 + 1"
    );

    // Match 3: a BETTER spell (5/10) must overwrite the record.
    let third = play_cricket_bowling_match(
        &bowler_config,
        &bowler.profile.id,
        5,
        10,
        models::Overs { overs: 6, balls: 0 },
    )
    .await;
    let cricket = bowling_stats_after(&bowler_config, 3, &third).await;
    let best = cricket.best_bowling.expect("best bowling after match 3");
    assert_eq!(
        (
            best.wickets,
            best.runs_conceded,
            best.overs.overs,
            best.overs.balls
        ),
        (5, 10, 6, 0),
        "a better spell must overwrite the existing record"
    );
    assert_eq!(cricket.wickets, 9, "career wickets: 3 + 1 + 5");
}

/// A football match's goal log credits goals and assists separately, excludes
/// own goals from the scorer's own tally, and tracks both `best_goals` and
/// `best_goal_contributions` (goals + assists in the same match).
#[tokio::test]
async fn football_stats_track_goals_assists_and_best_goal_contributions() {
    let (owner_config, owner) = new_user().await;
    let (teammate_config, teammate) = new_user().await;
    let (opponent_config, opponent) = new_user().await;

    let mut input = match_between(
        "Football Match",
        &[&owner.profile.id, &teammate.profile.id],
        &[&opponent.profile.id],
    );
    input.match_type = models::MatchType::Football;
    let created = owner_config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    accept_match_invitation(&teammate_config, &created.id).await;
    accept_match_invitation(&opponent_config, &created.id).await;

    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = side_id_for_user(&created, &opponent.profile.id);
    let owner_pid = player_id_for_user(&created, &owner.profile.id);
    let teammate_pid = player_id_for_user(&created, &teammate.profile.id);
    let opponent_pid = player_id_for_user(&created, &opponent.profile.id);

    // Owner scores twice, assists the teammate's goal, and the opponent puts
    // one in their own net (which must NOT count toward the opponent's own
    // "goals").
    let mut goal1 = models::FootballGoalEvent {
        side_id: side_a.clone(),
        scorer_player_id: None,
        assist_player_id: None,
        own_goal: false,
        penalty: false,
        minute: None,
        occurred_at: None,
    };
    goal1.scorer_player_id = Some(owner_pid.clone());
    let mut goal2 = models::FootballGoalEvent {
        side_id: side_a.clone(),
        scorer_player_id: None,
        assist_player_id: None,
        own_goal: false,
        penalty: false,
        minute: None,
        occurred_at: None,
    };
    goal2.scorer_player_id = Some(owner_pid.clone());
    let mut goal3 = models::FootballGoalEvent {
        side_id: side_a.clone(),
        scorer_player_id: None,
        assist_player_id: None,
        own_goal: false,
        penalty: false,
        minute: None,
        occurred_at: None,
    };
    goal3.scorer_player_id = Some(teammate_pid.clone());
    goal3.assist_player_id = Some(owner_pid.clone());
    let mut own_goal = models::FootballGoalEvent {
        side_id: side_a.clone(),
        scorer_player_id: None,
        assist_player_id: None,
        own_goal: true,
        penalty: false,
        minute: None,
        occurred_at: None,
    };
    own_goal.scorer_player_id = Some(opponent_pid.clone());

    let score_tally = std::collections::HashMap::from([(side_a.clone(), 4), (side_b.clone(), 0)]);
    let mut football_score = models::ScoreFootballScore {
        type_: models::ScoreFootballScoreType::Football,
        score: score_tally,
        goals: None,
        cards: None,
        substitutions: None,
        period: None,
        period_times: None,
        penalty_shootout: None,
        penalty_shootout_score: None,
        players: std::collections::HashMap::new(),
    };
    football_score.goals = Some(vec![goal1, goal2, goal3, own_goal]);

    grant_side_admin(&owner_config, &created.id, &side_b, &opponent.profile.id).await;
    let updated = opponent_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(models::Score::FootballScore(football_score)),
                winner_side_id: Some(side_a.clone()),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("patch football score");
    let submission_id = updated
        .pending_score
        .expect("pending score after patch")
        .submission_id;
    owner_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm football score");

    let football = eventually("owner's goal and goal contribution records", || async {
        let stats = owner_config
            .api()
            .get_current_user()
            .result()
            .await
            .expect("get me")
            .profile
            .stats;
        stats.football.filter(|s| {
            s.matches_played == 1 && s.best_goals.is_some() && s.best_goal_contributions.is_some()
        })
    })
    .await;
    assert_eq!(football.wins, 1);
    assert_eq!(football.goals, 2);
    assert_eq!(football.assists, 1);

    let best_goals = football.best_goals.expect("best goals recorded");
    assert_eq!(best_goals.value, 2);
    let best_contributions = football
        .best_goal_contributions
        .expect("best goal contributions recorded");
    assert_eq!(best_contributions.value, 3, "2 goals + 1 assist");

    assert_matches_played_reaches(&opponent_config, models::MatchType::Football, 1, "opponent")
        .await;
    let opponent_profile = opponent_config
        .api()
        .get_current_user()
        .result()
        .await
        .expect("get me")
        .profile;
    let opponent_football = opponent_profile.stats.football.expect("football stats");
    assert_eq!(opponent_football.losses, 1);
    assert_eq!(
        opponent_football.goals, 0,
        "an own goal must not credit the scoring-against player's own goals tally"
    );
}

/// A netball match's goal log credits each scorer's own `goals` — a
/// two-point-zone goal counts once (it's one goal, worth two on the board) —
/// alongside the usual played/won/lost.
#[tokio::test]
async fn netball_stats_track_goals_scored() {
    let (owner_config, owner) = new_user().await;
    let (teammate_config, teammate) = new_user().await;
    let (opponent_config, opponent) = new_user().await;

    let mut input = match_between(
        "Netball Match",
        &[&owner.profile.id, &teammate.profile.id],
        &[&opponent.profile.id],
    );
    input.match_type = models::MatchType::Netball;
    let created = owner_config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    accept_match_invitation(&teammate_config, &created.id).await;
    accept_match_invitation(&opponent_config, &created.id).await;

    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = side_id_for_user(&created, &opponent.profile.id);
    let owner_pid = player_id_for_user(&created, &owner.profile.id);
    let teammate_pid = player_id_for_user(&created, &teammate.profile.id);
    let opponent_pid = player_id_for_user(&created, &opponent.profile.id);

    let goal = |side: &str, scorer: &str, two_points: bool| {
        let mut g = models::NetballGoalEvent {
            side_id: side.to_string(),
            scorer_player_id: None,
            scorer_position: None,
            two_points,
            minute: None,
            occurred_at: None,
        };
        g.scorer_player_id = Some(scorer.to_string());
        g
    };
    let score_tally = std::collections::HashMap::from([(side_a.clone(), 4), (side_b.clone(), 1)]);
    let mut netball_score = models::ScoreNetballScore {
        type_: models::ScoreNetballScoreType::Netball,
        score: score_tally,
        goals: None,
        fouls: None,
        period: None,
        period_times: None,
        period_scores: None,
        players: std::collections::HashMap::new(),
    };
    netball_score.goals = Some(vec![
        goal(&side_a, &owner_pid, false),
        goal(&side_a, &owner_pid, true),
        goal(&side_a, &teammate_pid, false),
        goal(&side_b, &opponent_pid, false),
    ]);

    grant_side_admin(&owner_config, &created.id, &side_b, &opponent.profile.id).await;
    let updated = opponent_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(models::Score::NetballScore(netball_score)),
                winner_side_id: Some(side_a.clone()),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("patch netball score");
    let submission_id = updated
        .pending_score
        .expect("pending score after patch")
        .submission_id;
    owner_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm netball score");

    assert_matches_played_reaches(&owner_config, models::MatchType::Netball, 1, "owner").await;
    let owner_netball = owner_config
        .api()
        .get_current_user()
        .result()
        .await
        .expect("get me")
        .profile
        .stats
        .netball
        .expect("netball stats");
    assert_eq!(owner_netball.wins, 1);
    assert_eq!(
        owner_netball.goals, 2,
        "two goals, one of them a two-pointer — counted as goals, not points"
    );

    assert_matches_played_reaches(&opponent_config, models::MatchType::Netball, 1, "opponent")
        .await;
    let opponent_netball = opponent_config
        .api()
        .get_current_user()
        .result()
        .await
        .expect("get me")
        .profile
        .stats
        .netball
        .expect("netball stats");
    assert_eq!(opponent_netball.losses, 1);
    assert_eq!(opponent_netball.goals, 1);
}

/// A match confirmed with no winner is a draw for every participant: neither
/// side's win nor loss is credited, only `draws`.
#[tokio::test]
async fn a_drawn_match_credits_draws_not_wins_or_losses() {
    let (owner_config, owner) = new_user().await;
    let (opponent_config, opponent) = new_user().await;

    let created = owner_config
        .api()
        .create_match(&match_between(
            "Drawn Match",
            &[&owner.profile.id],
            &[&opponent.profile.id],
        ))
        .result()
        .await
        .expect("create match");
    accept_match_invitation(&opponent_config, &created.id).await;

    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = side_id_for_user(&created, &opponent.profile.id);

    grant_side_admin(&owner_config, &created.id, &side_b, &opponent.profile.id).await;
    let updated = opponent_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(&side_a, &side_b, 2, 2)),
                winner_side_id: None,
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("patch drawn score");
    let submission_id = updated
        .pending_score
        .expect("pending score after patch")
        .submission_id;
    owner_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm drawn score");

    for (config, whose) in [(&owner_config, "owner"), (&opponent_config, "opponent")] {
        assert_matches_played_reaches(config, models::MatchType::Tennis, 1, whose).await;
        let profile = config
            .api()
            .get_current_user()
            .result()
            .await
            .expect("get me")
            .profile;
        let tennis = profile.stats.tennis.expect("tennis stats");
        assert_eq!(tennis.matches_played, 1, "{whose}");
        assert_eq!(tennis.wins, 0, "{whose} drew, so no win");
        assert_eq!(tennis.draws, 1, "{whose} drew");
        assert_eq!(tennis.losses, 0, "{whose} drew, so no loss");
    }
}

/// A previous best can still be visible after a better match's counters land.
async fn bowling_stats_after(
    config: &Client,
    played: i32,
    best_match_id: &str,
) -> models::CricketPlayerStats {
    eventually(
        &format!("best bowling from {best_match_id} after {played} matches"),
        || async {
            let stats = config
                .api()
                .get_current_user()
                .result()
                .await
                .expect("get me")
                .profile
                .stats;
            stats.cricket.filter(|s| {
                s.matches_played == played
                    && s.best_bowling
                        .as_ref()
                        .is_some_and(|b| b.match_id == best_match_id)
            })
        },
    )
    .await
}

/// Create, score, and confirm a completed cricket match where `bowler_id`
/// (on side "a", against a fresh opponent on side "b") takes `wickets` for
/// `runs_conceded` off `overs` — the minimal shape needed to drive
/// `best_bowling_figures_only_ratchet_up_across_matches` across several
/// matches without repeating the full scorecard setup each time.
async fn play_cricket_bowling_match(
    bowler_config: &Client,
    bowler_id: &str,
    wickets: u32,
    runs_conceded: u32,
    overs: models::Overs,
) -> String {
    let (batter_config, batter) = new_user().await;

    let mut input = match_between("Cricket Match", &[bowler_id], &[&batter.profile.id]);
    input.match_type = models::MatchType::Cricket;
    let created = bowler_config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    accept_match_invitation(&batter_config, &created.id).await;

    let side_a = side_id_for_user(&created, bowler_id);
    let side_b = side_id_for_user(&created, &batter.profile.id);
    let bowler_pid = player_id_for_user(&created, bowler_id);

    let mut innings = models::CricketScoreInnings {
        batting_side_id: side_b.clone(),
        bowling_side_id: side_a.clone(),
        runs: runs_conceded + 20,
        wickets,
        overs: models::Overs {
            overs: 20,
            balls: 0,
        },
        declared: false,
        batting: None,
        bowling: None,
        fall_of_wickets: None,
        extras: None,
    };
    innings.bowling = Some(vec![models::CricketBowlingEntry {
        player_id: bowler_pid,
        overs,
        maidens: 0,
        runs_conceded,
        wickets,
        wides: 0,
        no_balls: 0,
    }]);

    let score = models::Score::CricketScore(models::ScoreCricketScore {
        type_: models::ScoreCricketScoreType::Cricket,
        innings: vec![innings],
        recent_deliveries: None,
        next_ball_context: None,
        awaiting_next_innings: None,
        players: std::collections::HashMap::new(),
    });

    grant_side_admin(bowler_config, &created.id, &side_b, &batter.profile.id).await;
    let updated = batter_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(score),
                winner_side_id: Some(side_a),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("patch cricket score");
    let submission_id = updated
        .pending_score
        .expect("pending score after patch")
        .submission_id;
    bowler_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm cricket score");
    created.id
}
