use std::collections::HashMap;

use super::*;
use poem_openapi::types::ToJSON;

/// Round-tripping through the DAO mirror must reproduce the same wire
/// JSON as the original — the property that actually matters here, since
/// a mapping bug is a value silently changing shape or going missing.
/// Compared via JSON rather than a derived `PartialEq` (the API types
/// don't derive it) so this doesn't need extra derives just for testing.
/// Each sport's own cases live alongside that sport's types in
/// `crate::sports::{football,cricket,netball}`'s own tests — this only
/// covers the two sport-agnostic shapes (`Simple`/`Sets`) that live here
/// in `mapping.rs` itself.
#[test]
fn score_round_trips_through_dao_mirror() {
    let scores = vec![
        Score::Simple(SimpleScore {
            entries: HashMap::from([("side_red".to_string(), 3), ("side_blue".to_string(), 1)]),
        }),
        Score::Sets(SetsScore {
            entries: HashMap::from([
                ("side_red".to_string(), vec![6, 4, 7]),
                ("side_blue".to_string(), vec![4, 6, 5]),
            ]),
        }),
    ];

    for score in scores {
        let original_json = score.to_json();
        let round_tripped = score_from_record(&score_to_record(&score));
        assert_eq!(original_json, round_tripped.to_json());
    }
}

// -----------------------------------------------------------------------
// Ranked matches: the ladder, and the lock on changing the flag
// -----------------------------------------------------------------------

/// A ranked squash match nobody has played yet, starting at `starts_at`.
fn scheduled_match(starts_at: &str) -> MatchRecord {
    MatchRecord {
        id: "m1".to_string(),
        created_by_user_id: "u1".to_string(),
        name: "Tuesday".to_string(),
        description: String::new(),
        match_type: "squash".to_string(),
        status: "scheduled".to_string(),
        starts_at: starts_at.to_string(),
        allow_unassigned: true,
        total_player_count: 0,
        location: None,
        series_id: None,
        tournament_id: None,
        tournament_round: None,
        sides: HashMap::new(),
        header_photos: Vec::new(),
        authority: HashMap::new(),
        side_authority: HashMap::new(),
        confirmed_score: None,
        pending_score: None,
        like_count: 0,
        comment_count: 0,
        live_seq: 0,
        live_tip_seq: None,
        format: None,
        ranked: true,
        open_join: None,
        open_joined_count: 0,
        created_at: "2026-01-01T00:00:00.000Z".to_string(),
    }
}

/// The "now" the lock tests judge against: midday on the day the fixtures
/// are scheduled.
fn lock_now() -> chrono::DateTime<chrono::Utc> {
    parse_ts("2026-06-01T12:00:00.000Z")
}

/// The flag is free to change right up to the start. Anything stricter
/// would stop an organiser correcting a mis-click on a match nobody has
/// played yet, which is the only time the choice is genuinely free.
#[test]
fn ranked_is_open_until_the_match_starts() {
    assert_eq!(
        ranked_lock_reason(&scheduled_match("2026-06-01T18:00:00.000Z"), lock_now()),
        None
    );
}

/// The bug the lock exists to prevent: play the game, see the result, and
/// only *then* decide whether it counts. Once `starts_at` has passed the
/// outcome may be known, so the choice is closed even with no score typed
/// in.
#[test]
fn ranked_locks_once_the_match_has_started() {
    assert_eq!(
        ranked_lock_reason(&scheduled_match("2026-06-01T09:00:00.000Z"), lock_now()),
        Some("the match has already started")
    );
}

/// Nothing stops a match being scored before its scheduled start, so the
/// clock alone isn't enough: a submitted score closes the choice by itself.
#[test]
fn ranked_locks_on_a_submitted_score_even_before_the_start_time() {
    let mut m = scheduled_match("2026-06-01T18:00:00.000Z");
    m.pending_score = Some(PendingScoreRecord {
        submission_id: "s1".to_string(),
        score: ScoreRecord::Simple {
            entries: HashMap::new(),
        },
        winner_side_id: None,
        confirmations: Vec::new(),
    });
    assert_eq!(
        ranked_lock_reason(&m, lock_now()),
        Some("a score has already been submitted")
    );
}

/// What a check on `confirmed_score`/`pending_score` alone would miss: a
/// dispute *clears* `pending_score`, so a scored-then-disputed match has
/// neither field set. Without the status arm the lock would reopen on
/// exactly the match whose result everybody has already seen.
#[test]
fn ranked_stays_locked_after_a_submitted_score_is_disputed() {
    let mut m = scheduled_match("2026-06-01T18:00:00.000Z");
    m.status = "completed".to_string();
    assert_eq!(
        ranked_lock_reason(&m, lock_now()),
        Some("the match is no longer scheduled")
    );
}

/// A point reports the rating *after* its match, the band after it, and
/// the delta exactly as stored — not recomputed from the two ends, which
/// is what keeps a retuned scale from rewriting what a card once said.
#[test]
fn a_history_point_reports_the_rating_after_its_match() {
    let rec = agon_services_core::dao::records::RatingHistoryRecord {
        ladder: "squash".to_string(),
        match_id: "m1".to_string(),
        played_at: "2026-06-01T18:00:00.000Z".to_string(),
        movement: agon_services_core::dao::records::RatingMovementRecord {
            mu_before: 25.0,
            sigma_before: 8.333,
            mu_after: 26.0,
            sigma_after: 7.5,
            // Deliberately not what the mu change implies, so the test
            // can tell a stored delta from a recomputed one.
            display_delta: 7,
        },
        applied_at: "2026-06-02T09:00:00.000Z".to_string(),
    };

    let point = rating_history_point_from_record(&rec);
    assert_eq!(point.match_id, "m1");
    assert_eq!(point.delta, 7, "the stored delta, not mu_after - mu_before");
    assert_eq!(point.rating, display(26.0, 7.5).rating);
    assert_eq!(point.confidence, display(26.0, 7.5).confidence);
    assert_eq!(point.rating_before, 1500, "mu 25 is the scale's origin");
    assert!(
        point.confidence < display(25.0, 8.333).confidence,
        "the band narrows as sigma falls, which is what the chart shows"
    );
}

/// Every shape a match is served in agrees about whether it is ranked.
///
/// The three mappers are separate functions over the same record, so
/// nothing but a test stops one of them being updated and the others
/// not — which is exactly how the feed and search ended up unable to
/// mark a ranked match while the detail page could.
#[test]
fn ranked_is_carried_into_every_match_shape() {
    let ranked = scheduled_match("2026-06-01T18:00:00.000Z");
    let users = HashMap::new();
    let tournaments = HashMap::new();

    let detail = match_from_records(&ranked, &[], &[], false, &tournaments);
    let feed = feed_match_from_records(
        &ranked,
        &[],
        &users,
        Vec::new(),
        0,
        None,
        false,
        false,
        Vec::new(),
        false,
        &tournaments,
    );
    let hit = search_match_from_records(&ranked, &[], &users, None, false, &tournaments);

    assert!(detail.ranked && feed.ranked && hit.ranked);
    let ladder = Some("squash".to_string());
    assert_eq!(detail.rating_ladder, ladder);
    assert_eq!(feed.rating_ladder, ladder);
    assert_eq!(hit.rating_ladder, ladder);
}

/// A friendly carries no ladder in any shape — `rating_ladder` is `Some`
/// exactly when `ranked`, which is what lets a client treat the two as
/// one fact rather than checking both.
#[test]
fn a_friendly_has_no_ladder_in_any_shape() {
    let mut friendly = scheduled_match("2026-06-01T18:00:00.000Z");
    friendly.ranked = false;
    let users = HashMap::new();
    let tournaments = HashMap::new();

    let detail = match_from_records(&friendly, &[], &[], false, &tournaments);
    let feed = feed_match_from_records(
        &friendly,
        &[],
        &users,
        Vec::new(),
        0,
        None,
        false,
        false,
        Vec::new(),
        false,
        &tournaments,
    );
    let hit = search_match_from_records(&friendly, &[], &users, None, false, &tournaments);

    assert!(!detail.ranked && !feed.ranked && !hit.ranked);
    assert_eq!(detail.rating_ladder, None);
    assert_eq!(feed.rating_ladder, None);
    assert_eq!(hit.rating_ladder, None);
}

/// The detail mapper never invents a movement: it has no viewer and no
/// reads, so `get_match` is the only thing that can fill this in, and a
/// mapper that quietly defaulted it to `Some(0)` would read as "this
/// match moved you nothing" on every other caller.
#[test]
fn the_mapper_leaves_the_viewers_delta_unset() {
    let m = match_from_records(&rated_match(), &[], &[], false, &HashMap::new());
    assert_eq!(m.viewer_rating_delta, None);
}

/// A series says whether its occurrences are ranked, and names the
/// ladder they count towards — the same `Some` exactly when `ranked`
/// relationship a match has, so a client can read a series' answer the
/// way it already reads a match's.
///
/// Worth a test of its own because the series mapper is a fourth copy of
/// that derivation, and a series is the one shape where the flag has to
/// survive asynchronously: it is what `materialize_series` reads months
/// later to decide an occurrence it generates then.
#[test]
fn a_series_carries_ranked_and_its_ladder() {
    let mut series = squash_series();
    assert!(!match_series_from_record(&series).ranked);
    assert_eq!(match_series_from_record(&series).rating_ladder, None);

    series.ranked = true;
    let mapped = match_series_from_record(&series);
    assert!(mapped.ranked);
    assert_eq!(mapped.rating_ladder, Some("squash".to_string()));
}

/// A weekly squash series, friendly.
fn squash_series() -> SeriesRecord {
    SeriesRecord {
        id: "series-1".to_string(),
        created_by_user_id: "u1".to_string(),
        match_type: "squash".to_string(),
        name: "Tuesday squash".to_string(),
        description: String::new(),
        location: None,
        header_photos: Vec::new(),
        frequency: "weekly".to_string(),
        weekday: 2,
        first_occurrence_starts_at: "2026-06-02T18:00:00.000Z".to_string(),
        timezone: "Europe/London".to_string(),
        ends: SeriesEndRecord::Never,
        sides: Vec::new(),
        ranked: false,
        authority: HashMap::new(),
        status: "active".to_string(),
        occurrences_generated: 1,
        created_at: "2026-06-01T10:00:00.000Z".to_string(),
    }
}

/// A squash match with a confirmed score, i.e. one the pipeline has
/// rated.
fn rated_match() -> MatchRecord {
    let mut m = scheduled_match("2026-06-01T18:00:00.000Z");
    m.status = "completed".to_string();
    m.confirmed_score = Some(ConfirmedScoreRecord {
        score: ScoreRecord::Simple {
            entries: HashMap::new(),
        },
        winner_side_id: None,
    });
    m
}

/// Each of the three rating inputs is refused on its own, and the score
/// is the one thing left open.
#[test]
fn a_rated_ranked_match_closes_its_rating_inputs() {
    let m = rated_match();
    assert_eq!(
        rated_ranked_edit_reason(&m, true, false, false),
        Some("a ranked match's roster is fixed once it has a score")
    );
    assert_eq!(
        rated_ranked_edit_reason(&m, false, true, false),
        Some("a ranked match can't be rescheduled once it has a score")
    );
    assert_eq!(
        rated_ranked_edit_reason(&m, false, false, true),
        Some("a ranked match's status is fixed once it has a score")
    );
    // Nothing the rating was built from: a score edit, or a rename.
    assert_eq!(rated_ranked_edit_reason(&m, false, false, false), None);
}

/// Before a score there is no rating to protect, and setting a match up
/// is mostly roster edits — so the lock mustn't apply yet. Getting this
/// wrong would make a ranked match impossible to organise.
#[test]
fn an_unscored_ranked_match_refuses_nothing() {
    let m = scheduled_match("2026-06-01T18:00:00.000Z");
    assert_eq!(rated_ranked_edit_reason(&m, true, true, true), None);
}

/// A friendly's roster was never anybody's rating input, so none of this
/// applies however the match was scored.
#[test]
fn a_scored_friendly_refuses_nothing() {
    let mut m = rated_match();
    m.ranked = false;
    assert_eq!(rated_ranked_edit_reason(&m, true, true, true), None);
}

/// **Regression.** The first version of this lock read the stored record
/// alone, which let a single PATCH walk through it and close it behind
/// itself: `{ score, ranked: false }` on a match still stored `scheduled`
/// with a future start recorded the result *and* de-ranked it. That is the
/// "log the game, see that you lost, then de-rank it" bug itself, and it
/// needs no trickery — playing before the scheduled slot is ordinary.
#[test]
fn ranked_cannot_be_flipped_by_the_same_request_that_submits_the_score() {
    let scheduled = scheduled_match("2026-06-01T18:00:00.000Z");
    assert_eq!(
        ranked_lock_reason(&scheduled, lock_now()),
        None,
        "the stored state alone still says the flag is open, which is the trap"
    );
    assert_eq!(
        ranked_lock_reason_for_update(
            &scheduled,
            "scheduled",
            "2026-06-01T18:00:00.000Z",
            true,
            lock_now()
        ),
        Some("this request submits a score")
    );
}

/// The same hole reached without a `score`: starting, completing or
/// cancelling the match in the same call. Mirrors the stored status arm,
/// so a PATCH can't reach in one step a state it couldn't reach in two.
#[test]
fn ranked_cannot_be_flipped_by_the_same_request_that_moves_the_status_on() {
    for status in ["in_progress", "completed", "cancelled"] {
        assert_eq!(
            ranked_lock_reason_for_update(
                &scheduled_match("2026-06-01T18:00:00.000Z"),
                status,
                "2026-06-01T18:00:00.000Z",
                false,
                lock_now()
            ),
            Some("this request takes the match out of scheduled"),
            "{status}"
        );
    }
}

/// ...and the clock arm: backdating the match into the past is the same
/// claim as "it has already been played".
#[test]
fn ranked_cannot_be_flipped_by_the_same_request_that_backdates_the_match() {
    assert_eq!(
        ranked_lock_reason_for_update(
            &scheduled_match("2026-06-01T18:00:00.000Z"),
            "scheduled",
            "2026-05-30T09:00:00.000Z",
            false,
            lock_now()
        ),
        Some("this request moves the start time into the past")
    );
}

/// The other direction, and why the stored record still counts: pushing
/// `starts_at` back into the future must not *re*open the flag on a match
/// that has already started. That request's resulting state is an innocent
/// scheduled match, so a resulting-state-only lock would let it through.
#[test]
fn ranked_cannot_be_reopened_by_rescheduling_a_started_match_into_the_future() {
    assert_eq!(
        ranked_lock_reason_for_update(
            &scheduled_match("2026-06-01T09:00:00.000Z"),
            "scheduled",
            "2026-06-08T18:00:00.000Z",
            false,
            lock_now()
        ),
        Some("the match has already started")
    );
}

/// An ordinary edit to a match nobody has played yet leaves the flag open:
/// the lock must stay off until something genuinely closes it, or an
/// organiser could never correct a mis-click.
#[test]
fn ranked_is_still_open_on_an_unplayed_match_being_edited() {
    assert_eq!(
        ranked_lock_reason_for_update(
            &scheduled_match("2026-06-01T18:00:00.000Z"),
            "scheduled",
            "2026-06-02T18:00:00.000Z",
            false,
            lock_now()
        ),
        None
    );
}

/// `rating_ladder` says where *this* result goes, not what the sport could
/// do: nothing for a friendly, even in a sport with a ladder. A ranked
/// match in a ladderless sport (which the API refuses to create) gets
/// nothing either, because nothing would rate it.
#[test]
fn a_rating_ladder_is_only_given_for_a_ranked_match() {
    let mut m = scheduled_match("2026-06-01T18:00:00.000Z");
    assert_eq!(rating_ladder(&m).as_deref(), Some("squash"));
    m.ranked = false;
    assert_eq!(rating_ladder(&m), None);
    m.ranked = true;
    m.match_type = "other".to_string();
    assert_eq!(rating_ladder(&m), None);
}

/// `other` can't be ranked and every modelled sport can, checked on the
/// tags `MatchType` really stores. The API's check takes a stored tag
/// while the engine maps its own `Sport` mirror, so this is what catches
/// the two drifting apart — a tag the engine didn't recognise would read
/// as `other` and quietly become unrankable.
#[test]
fn only_a_sport_without_a_ladder_is_unrankable() {
    for sport in [
        MatchType::Tennis,
        MatchType::Badminton,
        MatchType::Squash,
        MatchType::TableTennis,
        MatchType::Football,
        MatchType::Cricket,
        MatchType::Netball,
    ] {
        let tag = match_type_tag(&sport);
        assert_eq!(unrankable_sport_reason(tag), None, "{tag}");
    }
    assert!(
        unrankable_sport_reason(match_type_tag(&MatchType::Other))
            .is_some_and(|reason| reason.contains("no rating ladder"))
    );
}

/// An invitation's match context reports whether the match is ranked
/// *now*, read from the match rather than the invitation: the organiser can
/// switch a match to ranked after inviting people, and the warning on the
/// accept screen has to follow. A match that can't be found reads as a
/// friendly instead of failing the page.
#[test]
fn an_invitation_context_reports_the_matchs_current_ranked_flag() {
    let context = InvitationContextRecord::Match {
        match_id: "m1".to_string(),
        match_name: "Tuesday".to_string(),
    };
    let resolve = |matches: &HashMap<String, MatchRecord>| {
        let InvitationContext::Match(ctx) = invitation_context_from_record(&context, matches)
        else {
            panic!("expected a match context");
        };
        (ctx.ranked, ctx.rating_ladder)
    };

    let mut m = scheduled_match("2026-06-01T18:00:00.000Z");
    assert_eq!(
        resolve(&HashMap::from([("m1".to_string(), m.clone())])),
        (true, Some("squash".to_string()))
    );
    m.ranked = false;
    assert_eq!(
        resolve(&HashMap::from([("m1".to_string(), m)])),
        (false, None)
    );
    assert_eq!(resolve(&HashMap::new()), (false, None));
}

// -----------------------------------------------------------------------
// Rating consent: who may take a spot in, or wait for, a ranked match
// -----------------------------------------------------------------------

/// A profile named `name`, rated on nothing.
fn user_record(id: &str, name: &str) -> UserRecord {
    UserRecord {
        id: id.to_string(),
        email: format!("{id}@example.com"),
        name: name.to_string(),
        profile_image_url: None,
        follower_count: 0,
        following_count: 0,
        unread_count: 0,
        stats: UserStatsRecord::default(),
        ratings: HashMap::new(),
        created_at: "2026-01-01T00:00:00.000Z".to_string(),
        is_admin: false,
    }
}

/// The paths that put someone *else* in a ranked match sort out the
/// players who could never be rated there. That is now only players with
/// no account: there is no profile to keep a rating on, and the pipeline
/// refuses the match rather than rate a side around one of them.
///
/// Not being opted in used to belong here too, and deliberately counted a
/// missing profile as a refusal. Both are gone — a player nothing vouches
/// for is simply rated latently like everyone else.
#[test]
fn only_players_without_an_account_cannot_be_rated() {
    let unratable = unratable_players([
        (Some("in"), None),
        (Some("out"), None),
        (None, Some("Ringer")),
        (Some("ghost"), None),
        (None, None),
    ]);
    assert_eq!(
        unratable,
        UnratablePlayers {
            without_account: vec!["Ringer".to_string(), "an unnamed player".to_string()],
        }
    );
    assert_eq!(
        unratable_players([(Some("in"), None)]),
        UnratablePlayers::default()
    );
}

/// Each refusal is silent when there's nobody to refuse, and otherwise
/// names who. All three remaining refusals are about accounts, so all
/// three say so — there is no longer a second kind to report underneath.
#[test]
fn the_roster_refusals_name_who_and_what_to_do() {
    let nobody = UnratablePlayers::default();
    assert_eq!(ranked_added_players_reason(&nobody), None);
    assert_eq!(switch_to_ranked_reason(&nobody), None);
    assert_eq!(ranked_guest_invites_reason(&nobody), None);

    let guest = UnratablePlayers {
        without_account: vec!["Ringer".to_string()],
    };
    for reason in [
        ranked_added_players_reason(&guest).unwrap(),
        switch_to_ranked_reason(&guest).unwrap(),
        ranked_guest_invites_reason(&guest).unwrap(),
    ] {
        assert!(reason.contains("Agon account"), "{reason}");
        assert!(reason.contains("Ringer"), "{reason}");
    }

    // The refusals on an existing match tell you to take the guest off
    // it. The creation one can't say that — nothing has been created, and
    // the organiser is mid-invite — so it names the two choices actually
    // still open instead.
    assert!(
        switch_to_ranked_reason(&guest).unwrap().contains("remove"),
        "a switch is refused on a match the guests are already on"
    );
    let creating = ranked_guest_invites_reason(&guest).unwrap();
    assert!(!creating.contains("remove"), "{creating}");
    assert!(creating.contains("friendly"), "{creating}");
}

fn rated(matches_rated: u64) -> agon_services_core::dao::records::RatingRecord {
    agon_services_core::dao::records::RatingRecord {
        mu: 27.0,
        sigma: 2.0,
        matches_rated,
        last_rated_at: "2026-09-15T10:00:00.000Z".to_string(),
    }
}

/// **The leak boundary.** A rating exists for every ladder a user has
/// played a ranked match on, and only a placed one may leave the
/// service. One short of the threshold is one short, and the filter is
/// here rather than at each caller because a number withheld in four
/// responses and sent in the fifth is withheld nowhere.
#[test]
fn only_a_placed_rating_is_published() {
    let mut user = user_record("u1", "Sam");
    user.ratings = HashMap::from([
        ("squash".to_string(), rated(PLACEMENT_MATCHES)),
        ("tennis".to_string(), rated(PLACEMENT_MATCHES + 30)),
        ("netball".to_string(), rated(PLACEMENT_MATCHES - 1)),
    ]);

    let published = published_ratings_from_record(&user);
    assert_eq!(
        published
            .iter()
            .map(|r| r.ladder.as_str())
            .collect::<Vec<_>>(),
        vec!["squash", "tennis"]
    );
    let squash = &published[0];
    assert_eq!(squash.matches_rated, PLACEMENT_MATCHES as u32);
    assert_eq!(squash.floor, squash.rating - squash.confidence);
}

/// The two lists partition the ladders a user has a rating on: squash is
/// published, netball is placing, and neither appears twice. There is no
/// third state to fall into, which is the property worth a test — it is
/// what lets a client render "where do I stand" from the two fields
/// without asking what a ladder in neither would mean.
#[test]
fn placements_hold_exactly_the_ladders_a_rating_does_not() {
    let mut user = user_record("u1", "Sam");
    user.ratings = HashMap::from([
        ("squash".to_string(), rated(PLACEMENT_MATCHES)),
        ("netball".to_string(), rated(2)),
        ("tennis".to_string(), rated(1)),
    ]);

    let placements = rating_placements_from_record(&user);
    assert_eq!(
        placements
            .iter()
            .map(|p| (p.ladder.as_str(), p.played, p.required))
            .collect::<Vec<_>>(),
        vec![
            ("netball", 2, PLACEMENT_MATCHES as u32),
            ("tennis", 1, PLACEMENT_MATCHES as u32),
        ]
    );
    let published: Vec<String> = published_ratings_from_record(&user)
        .into_iter()
        .map(|r| r.ladder)
        .collect();
    assert_eq!(published, vec!["squash".to_string()]);
    for placing in &placements {
        assert!(!published.contains(&placing.ladder), "{}", placing.ladder);
    }
}
