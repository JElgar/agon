use crate::models::{Photo, UserStats};
use poem_openapi::Object;

/// Lifetime stats common to every sport: matches played and the outcome
/// breakdown (win/draw/loss), plus a derived win percentage. Also the full
/// shape for a sport with no richer per-player detail to add (tennis,
/// badminton, squash, table tennis, "other") — each fully-modeled sport's own
/// stats type (`crate::sports::<sport>`) flattens this in and adds its own
/// fields on top.
#[derive(Object)]
pub struct GenericPlayerStats {
    pub matches_played: i32,
    pub wins: i32,
    pub draws: i32,
    pub losses: i32,
    /// `None` when no confirmed matches have been played yet — display as
    /// "-", not 0%.
    pub win_percentage: Option<f32>,
    // TODO Elo
}

/// A personal-best single-match value for one counter, plus the match it
/// happened in — e.g. "5 wickets" and the match id of that bowling
/// performance. `None` on the containing stats until the counter's ever
/// been above zero in a single match. Only ever increases — see
/// `agon_services_core::dao::stats::Dao::update_best_figures` for why a downward
/// re-score or a cancelled match doesn't retroactively revise it.
#[derive(Object)]
pub struct BestFigure {
    pub value: i32,
    pub match_id: String,
}

#[derive(Object)]
pub struct UserProfile {
    pub id: String,
    pub name: String,
    /// Profile image. Uploaded by the client directly to object storage
    /// (Supabase Storage); the API only stores/returns the resulting URL.
    pub profile_image: Option<Photo>,
    pub stats: UserStats,
    pub follower_count: u32,
    pub following_count: u32,
    /// Whether the requesting user follows this profile. False for your own.
    pub is_followed_by_me: bool,
    /// This user's **published** ratings, ordered by ladder.
    ///
    /// A ladder is absent until they have five ranked matches behind them on
    /// it. Everybody who plays a ranked match is rated for it, but a rating
    /// still in its placements is shown to nobody — not to other users, and
    /// not to the user themselves. There is deliberately no field anywhere
    /// that exposes one: a brand-new rating reads as `1500 ±750` and moves
    /// eighty points a game, which is `σ` being honest rather than a number
    /// anybody should be judged on. `User::rating_placements` is what the
    /// player sees instead, and only the player.
    pub ratings: Vec<LadderRating>,
}

/// One ladder a user has a published rating on.
#[derive(Object)]
pub struct LadderRating {
    /// The ladder, as `Match.rating_ladder` names it (e.g. `"tennis"`).
    pub ladder: String,
    /// The headline number. 1500 is an average, unproven player.
    pub rating: i32,
    /// The `±` half-width to show beside it. Wide for a freshly placed
    /// player and narrowing as they play.
    pub confidence: i32,
    /// `rating - confidence`: the conservative value, for anything that
    /// ranks or gates rather than displays.
    pub floor: i32,
    /// Ranked matches behind this rating — the "· 12 games" beside it. Every
    /// match that moved it, since friendlies move nothing.
    pub matches_rated: u32,
}

/// Progress towards a published rating on one ladder.
#[derive(Object)]
pub struct LadderPlacement {
    /// The ladder, as `Match.rating_ladder` names it.
    pub ladder: String,
    /// Ranked matches played so far.
    pub played: u32,
    /// How many are needed in all before the rating is published.
    pub required: u32,
}

/// One point on a rating-over-time chart: where a player's rating stood after
/// one rated match, and the step that got it there.
#[derive(Object)]
pub struct RatingHistoryPoint {
    /// The match this point is the effect of.
    pub match_id: String,
    /// When that match was **played** (its `starts_at`) — not when its rating
    /// was applied. Played order is what the collection is sorted by, so a
    /// result confirmed late is still plotted where it belongs.
    pub played_at: chrono::DateTime<chrono::Utc>,
    /// The rating after this match: the value to plot.
    pub rating: i32,
    /// The `±` half-width after this match, for the confidence band. It
    /// narrows as a player settles, which is most of what a new player's
    /// chart has to show.
    pub confidence: i32,
    /// `rating - confidence` after this match.
    pub floor: i32,
    /// The rating this match started from.
    ///
    /// **Not redundant with the previous point's `rating`, and that is the
    /// reason it is here.** Ratings are applied in confirmation order but
    /// plotted in played order, so a match confirmed after a later one was
    /// already folded in starts from a rating no earlier *point* ever had.
    /// Comparing the two is how a client tells where its line is genuinely
    /// discontinuous, and draws it without implying a step that never
    /// happened. See `RepairTrigger::OutOfOrder` in `agon_worker`.
    pub rating_before: i32,
    /// The movement as the player was shown it on the day — the "+18" on a
    /// match card.
    ///
    /// Stored rather than recomputed from `rating_before` and `rating`,
    /// deliberately. Every other number here goes through `rating::scale` on
    /// read so that retuning the scale moves every chart at once; this one is
    /// a record of what the player was actually told, and recomputing it
    /// would rewrite history.
    pub delta: i32,
}

/// A page of one player's rating history on one ladder, **oldest first**.
#[derive(Object)]
pub struct RatingHistoryPage {
    pub items: Vec<RatingHistoryPoint>,
    /// Pass back as `cursor` for the next page; `None` on the last one.
    pub next_cursor: Option<String>,
}

/// The authenticated user's own view: their public `profile` plus private fields
/// (e.g. email) that only they can see. Returned by `/users/me`.
#[derive(Object)]
pub(crate) struct User {
    /// Private to the user. Unique across all users.
    pub(crate) email: String,
    /// The same public profile others see (id, name, image, stats, follower
    /// counts).
    pub(crate) profile: UserProfile,
    /// Ladders this user has a rating on but has not been placed on, with
    /// how far through their placement matches they are — the "3 more games"
    /// a client shows in place of a rating.
    ///
    /// Private, and the only thing a user sees while placing: the rating
    /// being settled is deliberately not here, because it is moving fast by
    /// design and showing it would be showing a number we are in the middle
    /// of disagreeing with. Progress is theirs to see; a stranger reading it
    /// would be reading a hint about a number being withheld.
    ///
    /// A ladder appears in exactly one of this and `UserProfile::ratings`,
    /// never both.
    pub(crate) rating_placements: Vec<LadderPlacement>,
    /// Whether this account can use the admin panel (`agon_service::admin`).
    /// Private, same as `email` — nobody else's admin status is any of a
    /// caller's business.
    pub(crate) is_admin: bool,
}

#[derive(Object)]
pub(crate) struct CreateUserInput {
    /// The user's display name. The email is NOT accepted here — it's taken from
    /// the verified JWT (`email` claim), so a caller can't sign up as an
    /// arbitrary/other email.
    pub(crate) name: String,
}

/// Editable fields on the current user's own profile. All optional — only
/// supplied fields change. `profile_image_asset_id` references an `Asset` the
/// client created via `POST /assets`; the server rejects it unless the asset
/// is `Uploaded`, and resolves it to the stored image URL. None leaves the image
/// unchanged.
#[derive(Object)]
pub(crate) struct UpdateUserInput {
    pub(crate) name: Option<String>,
    pub(crate) profile_image_asset_id: Option<String>,
    // Note: no `email` field. Email is owned by the identity provider (the JWT
    // `email` claim), not user-editable through the API — accepting it here would
    // be both a no-op (the DAO doesn't update email) and misleading.
}

/// One page of users (e.g. followers / following). `next_cursor` absent => end.
#[derive(Object)]
pub(crate) struct UserPage {
    pub(crate) items: Vec<UserProfile>,
    pub(crate) next_cursor: Option<String>,
}

/// `agon_core::team_builder::scale` mirrors the rating engine's constants
/// because the engine itself can't be built for wasm. This is the one place
/// that can see both crates, so it's where drift between them is caught.
#[cfg(test)]
mod team_builder_scale_tests {
    use agon_core::team_builder::scale as tb;
    use agon_services_core::rating as engine;

    #[test]
    fn team_builder_scale_matches_the_rating_engine() {
        assert_eq!(tb::INITIAL_MU, engine::INITIAL_MU);
        assert_eq!(tb::INITIAL_SIGMA, engine::INITIAL_SIGMA);
        assert_eq!(tb::BETA, engine::BETA);
        assert_eq!(tb::PLACEMENT_MATCHES, engine::PLACEMENT_MATCHES);
        assert_eq!(tb::RATING_ORIGIN, engine::RATING_ORIGIN);
        assert_eq!(tb::SCALE, engine::SCALE);
        assert_eq!(tb::CONFIDENCE_SIGMAS, engine::CONFIDENCE_SIGMAS);
        for mu in [12.0, 25.0, 31.4] {
            assert_eq!(tb::display_rating(mu), engine::display_rating(mu));
        }
    }
}
