use crate::support::assertions::eventually;
use agon_client::ApiCall;
use agon_client::Client;
use agon_client::models;

/// The caller's own `matches_played` for a sport (0 if they have no stat row for
/// it yet). Reads `/users/me`, whose profile carries one field per sport.
pub(crate) async fn my_matches_played(config: &Client, sport: models::MatchType) -> i32 {
    let me = config
        .api()
        .get_current_user()
        .result()
        .await
        .expect("get me");
    let stats = &me.profile.stats;
    let matches_played = match sport {
        models::MatchType::Cricket => stats.cricket.as_ref().map(|s| s.matches_played),
        models::MatchType::Football => stats.football.as_ref().map(|s| s.matches_played),
        models::MatchType::Tennis => stats.tennis.as_ref().map(|s| s.matches_played),
        models::MatchType::Badminton => stats.badminton.as_ref().map(|s| s.matches_played),
        models::MatchType::Squash => stats.squash.as_ref().map(|s| s.matches_played),
        models::MatchType::TableTennis => stats.table_tennis.as_ref().map(|s| s.matches_played),
        models::MatchType::Netball => stats.netball.as_ref().map(|s| s.matches_played),
        models::MatchType::Other => stats.other.as_ref().map(|s| s.matches_played),
    };
    matches_played.unwrap_or(0)
}

/// Poll the caller's own stats until they've played `expected` matches of a
/// sport. Stats are reconciled asynchronously by the accept saga (a roster link
/// doesn't touch match `#META`, so the stream-driven stats handler doesn't fire —
/// the saga reconciles the newly-linked player explicitly), so this is eventual.
pub(crate) async fn assert_matches_played_reaches(
    config: &Client,
    sport: models::MatchType,
    expected: i32,
    whose: &str,
) {
    eventually(
        &format!("{whose} to have played {expected} match(es)"),
        || async { (my_matches_played(config, sport).await == expected).then_some(()) },
    )
    .await;
}
