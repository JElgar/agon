use crate::models::{Location, MatchType};
use poem_openapi::{Enum, Object, Union};

// ===========================================================================
// Recurring match series (`POST /match-series`, `GET /match-series/:id`)
// ===========================================================================
//
// Deliberately a separate endpoint and input type from `CreateMatchInput`
// above, not a `repeat` field bolted onto it: a series template carries no
// player/roster/invite fields at all — series creation can't set players yet
// (team-linked sides only, no invite-list support for a series), so those
// fields shouldn't even be offered here, not just ignored if present.

/// A side template for a recurring match series. Narrower than
/// `CreateMatchSideInput` on purpose: `team_id` is required (a series only
/// supports team-linked sides — no ad-hoc/named-only sides, since there's no
/// invite-list support for a series template) and there's nothing
/// player/invite-adjacent at all.
#[derive(Object)]
pub(crate) struct CreateMatchSeriesSideInput {
    /// Caller-chosen temporary id, unique within the request — reused
    /// verbatim as the `CreateMatchSideInput.client_id` of every occurrence
    /// generated from this template.
    pub(crate) client_id: String,
    pub(crate) team_id: String,
    /// Derby override, same exception as `CreateMatchSideInput.name`: only
    /// valid alongside another side in this template sharing the same
    /// `team_id` (two sides from one team need a name each to be told
    /// apart) — otherwise the linked team is the name's source of truth, on
    /// every generated occurrence.
    pub(crate) name: Option<String>,
    /// Derby override, same exception as `CreateMatchSideInput.colour`.
    pub(crate) colour: Option<String>,
    /// Cap on this side's roster, applied to every generated occurrence.
    /// `None` = uncapped.
    pub(crate) max_players: Option<u32>,
}

/// `ends: OnDate`'s payload — the last calendar date (inclusive) an
/// occurrence may fall on, as `YYYY-MM-DD`.
#[derive(Object)]
pub(crate) struct CreateMatchSeriesEndOnDateInput {
    pub(crate) date: String,
}

/// `ends: AfterN`'s payload — the series' total occurrence count (including
/// the first), at least 1. No upper bound: `materialize_series` generates a
/// bounded series the same windowed way as an indefinite one (see
/// `CreateMatchSeriesEndInput`'s doc comment), so there's nothing a large
/// total would generate all at once.
#[derive(Object)]
pub(crate) struct CreateMatchSeriesEndAfterNInput {
    pub(crate) count: u32,
}

/// `ends: Never`'s payload — empty; `Never` carries no data of its own, only
/// the discriminator.
#[derive(Object)]
pub(crate) struct CreateMatchSeriesEndNeverInput {}

/// Where a series stops generating new occurrences. `OnDate`/`AfterN` are
/// bounded (at least 1 occurrence — `ends.date`/`ends.count` imply the
/// rest); `Never` is indefinite. Either way, `materialize_series` generates
/// occurrences the same windowed way: a small rolling window of not-yet-
/// started occurrences kept generated ahead of time, never everything
/// upfront — a bounded series' total just gives it a point to eventually
/// stop at, nothing more.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
pub(crate) enum CreateMatchSeriesEndInput {
    OnDate(CreateMatchSeriesEndOnDateInput),
    AfterN(CreateMatchSeriesEndAfterNInput),
    Never(CreateMatchSeriesEndNeverInput),
}

/// Create a recurring match series: a template plus a cadence, materialized
/// into independent matches (the series' "occurrences"). The first
/// occurrence is created synchronously (its id comes back in the response,
/// alongside the series); the rest are generated asynchronously — see
/// `GET /match-series/:id`'s `status` field.
#[derive(Object)]
pub(crate) struct CreateMatchSeriesInput {
    pub(crate) match_type: MatchType,
    /// Template value every generated occurrence starts from.
    pub(crate) name: String,
    /// Template value every generated occurrence starts from.
    pub(crate) description: String,
    /// Template value every generated occurrence starts from.
    pub(crate) location: Option<Location>,
    /// The first occurrence's start time — must be in the future, and its
    /// own weekday must match `weekday` below (the first occurrence has to
    /// actually land on the day the series recurs on). Also anchors the
    /// recurrence: later occurrences advance from this same time-of-day by
    /// `frequency`.
    pub(crate) starts_at: chrono::DateTime<chrono::Utc>,
    /// The IANA timezone `starts_at` was picked in (e.g. `Europe/London`) —
    /// every later occurrence advances in this zone's local wall-clock time,
    /// so the series' time-of-day stays fixed across DST transitions
    /// instead of drifting by the transition's offset.
    pub(crate) timezone: String,
    /// How often an occurrence recurs: "weekly" | "fortnightly" | "monthly"
    /// | "yearly".
    pub(crate) frequency: String,
    /// The recurrence day: 0 = Sunday .. 6 = Saturday.
    pub(crate) weekday: u8,
    /// When the series stops generating new occurrences. For `AfterN`/
    /// `OnDate` the implied occurrence count (direct for `AfterN`; computed
    /// from `starts_at` and `frequency` for `OnDate`) must be at least 1 —
    /// no upper bound. `Never` recurs indefinitely, with no count to
    /// validate at all.
    pub(crate) ends: CreateMatchSeriesEndInput,
    /// The opposing sides' templates, copied onto every generated
    /// occurrence. At least two are required, same as a one-off match.
    pub(crate) sides: Vec<CreateMatchSeriesSideInput>,
    /// Whether every occurrence counts towards the sport's rating ladder.
    /// Friendly by default, same as `CreateMatchInput.ranked` and for the
    /// same reason.
    ///
    /// This is the only moment a series' occurrences can be made ranked:
    /// generation is unattended, so there is nobody to ask once it is
    /// running, and an organiser who had to switch each generated occurrence
    /// by hand would be running a ranked ladder on a reminder. Set here, the
    /// choice is made once and every occurrence inherits it.
    ///
    /// Refused for a sport with no ladder (`other`), exactly as
    /// `CreateMatchInput.ranked` is. Nothing else is checked, and nothing
    /// else needs to be: a series' sides are team-linked with team self-join
    /// and no invite list, so the only players who can ever reach an
    /// occurrence are Agon accounts — which is the one thing a ranked match
    /// requires of a player (see `mapping::unratable_players`). An organiser
    /// adding someone by hand to a generated occurrence is still checked
    /// there, by `ranked_added_players_reason`.
    ///
    /// There is no series equivalent of `UpdateMatchInput.ranked`, because
    /// there is no `PATCH /match-series` at all. A series created friendly
    /// stays friendly; the occurrences it has already generated can each be
    /// switched individually, under the ordinary per-match ranked lock.
    pub(crate) ranked: Option<bool>,
}

/// A side template as returned by the API — the same shape as
/// `CreateMatchSeriesSideInput`, just named for the output side (mirrors
/// `CreateMatchSideInput`/`MatchSide`).
#[derive(Object)]
pub(crate) struct MatchSeriesSide {
    pub(crate) client_id: String,
    pub(crate) team_id: String,
    pub(crate) name: Option<String>,
    pub(crate) colour: Option<String>,
    pub(crate) max_players: Option<u32>,
}

/// Lifecycle of a recurring match series — independent of any one
/// occurrence's own `MatchStatus`. `Generating` is the brief transient state
/// right after creation while `materialize_series` tops up its first rolling
/// window of occurrences; it flips to `Active` once that happens (for an
/// indefinite series, generation then just keeps going in the background).
/// `Paused`/`Ended` aren't settable through any endpoint in this change —
/// that's a separate piece of work — but `materialize_series` already reacts
/// to both once something else sets them: `Paused` stops generation without
/// touching occurrences already created, `Ended` stops the workflow for
/// good.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub(crate) enum MatchSeriesStatus {
    Generating,
    Active,
    Paused,
    Ended,
}

#[derive(Object)]
pub(crate) struct MatchSeries {
    pub(crate) id: String,
    pub(crate) created_by_user_id: String,
    pub(crate) match_type: MatchType,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) location: Option<Location>,
    pub(crate) frequency: String,
    pub(crate) weekday: u8,
    pub(crate) ends: CreateMatchSeriesEndInput,
    pub(crate) sides: Vec<MatchSeriesSide>,
    /// Whether this series' occurrences are generated ranked — see
    /// `CreateMatchSeriesInput.ranked`. A series-level answer, and not
    /// necessarily any one occurrence's: each generated match carries its
    /// own `Match.ranked`, which an organiser may since have flipped.
    pub(crate) ranked: bool,
    /// The ladder those occurrences count towards (e.g. `"tennis"`) —
    /// derived from `match_type`, `Some` exactly when `ranked`, the same
    /// relationship `Match.rating_ladder` has to `Match.ranked`.
    pub(crate) rating_ladder: Option<String>,
    /// User ids holding `Admin` authority over the series (see
    /// `SetSeriesUserRoleInput`) — alongside `created_by_user_id`, who is
    /// always the owner and never listed here. Each is copied onto every
    /// occurrence generated from this point on, as that match's own
    /// `Admin`.
    pub(crate) admin_user_ids: Vec<String>,
    pub(crate) status: MatchSeriesStatus,
    /// How many occurrences have been created so far (including the first,
    /// created synchronously). For a bounded series (`ends: OnDate`/
    /// `AfterN`), climbs toward the total `ends` implies and then stops. For
    /// an indefinite series (`ends: Never`), keeps climbing for as long as
    /// `materialize_series` keeps its rolling window topped up — there's no
    /// total to stop at.
    pub(crate) occurrences_generated: u32,
    pub(crate) created_at: chrono::DateTime<chrono::Utc>,
}

/// `POST /match-series`'s response payload: the created series plus the id
/// of its synchronously-created first occurrence, so the client can
/// navigate straight to it (the same match it would land on creating a
/// one-off match today).
#[derive(Object)]
pub(crate) struct CreateMatchSeriesResult {
    pub(crate) series: MatchSeries,
    pub(crate) first_match_id: String,
}

/// One entry of `GET /match-series/:id/occurrences` — an occurrence this
/// series has generated so far, including the first (created synchronously
/// at series-creation time).
#[derive(Object)]
pub(crate) struct MatchSeriesOccurrence {
    /// 0-based position in the series.
    pub(crate) index: u32,
    pub(crate) starts_at: chrono::DateTime<chrono::Utc>,
    /// The occurrence's own, independently-fetchable match (`GET
    /// /matches/:id`).
    pub(crate) match_id: String,
    /// Set when the occurrence was converted to a tournament (players changed
    /// teams mid-match): the tournament is shown in the series in place of
    /// the match, since its later rounds aren't occurrences of the series.
    pub(crate) tournament_id: Option<String>,
    pub(crate) tournament_name: Option<String>,
}

/// One page of a series' occurrences (`GET /match-series/{series_id}/occurrences`).
/// `next_cursor` absent => end.
#[derive(Object)]
pub(crate) struct MatchSeriesOccurrencePage {
    pub(crate) items: Vec<MatchSeriesOccurrence>,
    pub(crate) next_cursor: Option<String>,
}
