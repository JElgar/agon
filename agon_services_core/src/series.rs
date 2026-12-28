//! Recurring match series occurrence-date arithmetic.
//!
//! Shared between `agon_service` (which validates the occurrence count a
//! create request implies, so it knows about this before any series is
//! persisted) and `agon_worker`'s `materialize_series` workflow (which uses
//! the exact same function to compute each remaining occurrence's date) —
//! kept in one place deliberately, so the two can never drift apart on what
//! "the next occurrence" means for a given frequency.

use chrono::{Datelike, TimeZone};

/// The calendar date of a series' occurrence at `index` (0-based; index 0 is
/// `first` itself), advancing from `first` at `frequency`. `None` for an
/// unrecognised frequency — callers validate `frequency` (one of "weekly" |
/// "fortnightly" | "monthly" | "yearly") before this is ever called, so
/// that's unreachable in practice, not a case worth a panic.
///
/// `weekly`/`fortnightly` just add whole weeks. `monthly`/`yearly` keep
/// `first`'s *ordinal* weekday-of-month (e.g. "the 2nd Tuesday") across the
/// month/year jump — a design decision made for this feature, not specified
/// by the data model: there's no single obvious meaning for "the Nth of the
/// month" once the series is anchored by a weekday rather than a
/// day-of-month, and this is the same rule most calendar apps use for
/// "monthly on the second Tuesday". A month too short for that ordinal (e.g.
/// a series anchored on a month's 5th Friday, landing in a 4-Friday month)
/// clamps to that month's last occurrence of the weekday instead of
/// skipping it.
pub fn occurrence_date(
    first: chrono::NaiveDate,
    frequency: &str,
    weekday: chrono::Weekday,
    index: u32,
) -> Option<chrono::NaiveDate> {
    match frequency {
        "weekly" => first.checked_add_signed(chrono::Duration::days(7 * i64::from(index))),
        "fortnightly" => first.checked_add_signed(chrono::Duration::days(14 * i64::from(index))),
        "monthly" => nth_weekday_of_month_offset(first, weekday, i64::from(index)),
        "yearly" => nth_weekday_of_month_offset(first, weekday, i64::from(index) * 12),
        _ => None,
    }
}

/// `first`'s ordinal weekday-of-month (the Nth `weekday` of its month),
/// advanced by `month_offset` months — clamped to the last occurrence of
/// `weekday` in the target month when that ordinal doesn't exist there.
/// Backs the `monthly`/`yearly` cases of [`occurrence_date`] (`yearly` is
/// simply `month_offset = 12 * years`).
fn nth_weekday_of_month_offset(
    first: chrono::NaiveDate,
    weekday: chrono::Weekday,
    month_offset: i64,
) -> Option<chrono::NaiveDate> {
    let ordinal = i64::from(first.day() - 1) / 7 + 1;
    let total_months = i64::from(first.month0()) + month_offset;
    let target_year = first.year() + i32::try_from(total_months.div_euclid(12)).ok()?;
    let target_month = u32::try_from(total_months.rem_euclid(12)).ok()? + 1;

    let mut days_with_weekday = Vec::new();
    let mut d = chrono::NaiveDate::from_ymd_opt(target_year, target_month, 1)?;
    while d.month() == target_month {
        if d.weekday() == weekday {
            days_with_weekday.push(d);
        }
        d = d.succ_opt()?;
    }
    let idx = usize::try_from(ordinal - 1).ok()?;
    days_with_weekday
        .get(idx)
        .or_else(|| days_with_weekday.last())
        .copied()
}

/// Whether a series may move from `current` to `target` (both one of
/// `SeriesRecord::status`'s values: "generating" | "active" | "paused" |
/// "ended"). `agon_service`'s `PATCH /match-series/:id` handler is the only
/// caller — kept here, pure, so the lifecycle rules are unit-testable
/// without the DAO/API plumbing around them.
///
/// `"generating"` is never a valid `target` — it's an internal transient
/// state the `materialize_series` workflow owns, not something a caller
/// sets. `"ended"` is terminal: nothing moves out of it.
pub fn series_status_transition_allowed(current: &str, target: &str) -> bool {
    match target {
        "paused" => matches!(current, "active" | "generating"),
        "active" => current == "paused",
        "ended" => current != "ended",
        _ => false,
    }
}

/// The full `starts_at` of the occurrence at `index` — [`occurrence_date`]
/// plus the time-of-day component every occurrence keeps fixed from `first`
/// (which here is the first occurrence's own full `starts_at`, not just its
/// date), both read in `timezone` (the series creator's own IANA zone, e.g.
/// `Europe/London`) rather than UTC — so "every Monday at 7pm" stays 7pm
/// local on both sides of a DST transition instead of drifting by the
/// transition's offset. `None` under the same conditions `occurrence_date`
/// returns `None` for.
///
/// Advancing in local time is the whole point: advancing in UTC (as this
/// used to) keeps the UTC time-of-day fixed and lets the *local* time-of-day
/// drift by whatever the zone's offset changes by across the transition —
/// e.g. a series anchored at 19:00 BST (UTC+1) would land its first
/// post-DST-end occurrence at 19:00 UTC, which reads back as 18:00 GMT
/// (UTC+0) to anyone in that zone.
pub fn occurrence_starts_at(
    first: chrono::DateTime<chrono::Utc>,
    timezone: chrono_tz::Tz,
    frequency: &str,
    weekday: chrono::Weekday,
    index: u32,
) -> Option<chrono::DateTime<chrono::Utc>> {
    let first_local = first.with_timezone(&timezone);
    let date = occurrence_date(first_local.date_naive(), frequency, weekday, index)?;
    let naive = date.and_time(first_local.time());
    Some(local_naive_to_utc(naive, timezone))
}

/// A series' anchor (`first`, its first occurrence's `starts_at`) moved to the
/// wall-clock time of `time_of`, both read in `timezone`. The anchor's local
/// date is kept, so the series recurs on the same days.
pub fn with_time_of_day(
    first: chrono::DateTime<chrono::Utc>,
    time_of: chrono::DateTime<chrono::Utc>,
    timezone: chrono_tz::Tz,
) -> chrono::DateTime<chrono::Utc> {
    let date = first.with_timezone(&timezone).date_naive();
    let time = time_of.with_timezone(&timezone).time();
    local_naive_to_utc(date.and_time(time), timezone)
}

/// Resolve a local wall-clock `naive` time in `timezone` to its UTC instant,
/// handling the two ways a DST transition can make that ambiguous:
/// - **Fall back** (clocks go back, e.g. 01:30 BST -> 00:30 GMT): `naive`
///   names two different instants. We take the earlier one (the
///   first/standard-offset occurrence of that wall-clock time) — an
///   arbitrary but stable tie-break; which one a reader would "mean" isn't
///   otherwise specified anywhere in the data model.
/// - **Spring forward** (clocks go forward, e.g. 00:30 -> 01:30 skips
///   00:30-01:00 entirely): `naive` names no instant at all. We shift
///   forward an hour at a time until we find one that exists — the
///   conventional resolution (e.g. what most calendar apps do with a
///   recurring event whose time falls in that gap).
fn local_naive_to_utc(
    naive: chrono::NaiveDateTime,
    timezone: chrono_tz::Tz,
) -> chrono::DateTime<chrono::Utc> {
    match timezone.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => dt.with_timezone(&chrono::Utc),
        chrono::LocalResult::Ambiguous(earliest, _latest) => earliest.with_timezone(&chrono::Utc),
        chrono::LocalResult::None => {
            // Bounded: real DST gaps are an hour (occasionally half an hour);
            // this just guards against ever looping on a pathological input.
            for hours in 1..=24 {
                let shifted = naive + chrono::Duration::hours(hours);
                if let chrono::LocalResult::Single(dt) = timezone.from_local_datetime(&shifted) {
                    return dt.with_timezone(&chrono::Utc);
                }
            }
            // Unreachable in practice (see above) — UTC has no DST, so
            // interpreting the naive time as UTC always succeeds and is a
            // safe fallback rather than panicking.
            naive.and_utc()
        }
    }
}

/// The `chrono::Weekday` for this codebase's `0 = Sunday .. 6 = Saturday`
/// convention (`SeriesRecord::weekday`, `CreateMatchSeriesInput::weekday`) —
/// *not* `chrono::Weekday`'s own ISO numbering, which starts the week on
/// Monday. `None` for anything outside `0..=6`.
pub fn weekday_from_sunday_index(n: u8) -> Option<chrono::Weekday> {
    use chrono::Weekday::{Fri, Mon, Sat, Sun, Thu, Tue, Wed};
    match n {
        0 => Some(Sun),
        1 => Some(Mon),
        2 => Some(Tue),
        3 => Some(Wed),
        4 => Some(Thu),
        5 => Some(Fri),
        6 => Some(Sat),
        _ => None,
    }
}

/// A pure defensive guard against a pathological `end` in
/// [`count_occurrences_through`] — e.g. an `OnDate` series ending in the
/// year 9999, which would otherwise make that function iterate date-by-date
/// (well, occurrence-by-occurrence; cheap per step, but still) hundreds of
/// thousands of times, repeated on every `materialize_series` cycle for that
/// series.
///
/// This is *not* a feature limit on how many occurrences a series may have
/// — there is none; a bounded series just keeps being windowed-generated
/// like any other until its `end` is reached, however far off that is — so
/// it stays private and uninvolved in anything create-time validation does.
/// Generous enough that no real `end` date should ever hit it (10,000
/// weekly occurrences alone is ~192 years), so a series whose true implied
/// count exceeds this is already in "data entry mistake" territory; such a
/// series would simply stop generating once this count is reached, which is
/// an acceptable defensive trade-off against an unbounded loop.
const COUNT_THROUGH_ITERATION_CAP: u32 = 10_000;

/// How many occurrences of `weekday` at `frequency`, starting at `first`
/// (inclusive, counted as occurrence 1), fall on or before `end`. See
/// [`COUNT_THROUGH_ITERATION_CAP`] for why this can't loop forever even for
/// a far-future `end`.
pub fn count_occurrences_through(
    first: chrono::NaiveDate,
    frequency: &str,
    weekday: chrono::Weekday,
    end: chrono::NaiveDate,
) -> u32 {
    let mut count = 0u32;
    while count <= COUNT_THROUGH_ITERATION_CAP {
        let Some(date) = occurrence_date(first, frequency, weekday, count) else {
            break;
        };
        if date > end {
            break;
        }
        count += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Weekday;

    fn date(y: i32, m: u32, d: u32) -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn weekly_adds_seven_days_per_index() {
        let first = date(2026, 6, 2); // a Tuesday
        assert_eq!(
            occurrence_date(first, "weekly", Weekday::Tue, 0),
            Some(first)
        );
        assert_eq!(
            occurrence_date(first, "weekly", Weekday::Tue, 1),
            Some(date(2026, 6, 9))
        );
        assert_eq!(
            occurrence_date(first, "weekly", Weekday::Tue, 4),
            Some(date(2026, 6, 30))
        );
    }

    #[test]
    fn fortnightly_adds_fourteen_days_per_index() {
        let first = date(2026, 6, 2);
        // index 2 => +28 days: June 2 -> June 30.
        assert_eq!(
            occurrence_date(first, "fortnightly", Weekday::Tue, 2),
            Some(date(2026, 6, 30))
        );
    }

    #[test]
    fn monthly_keeps_the_same_ordinal_weekday() {
        // 2026-06-02 is the 1st Tuesday of June.
        let first = date(2026, 6, 2);
        assert_eq!(
            occurrence_date(first, "monthly", Weekday::Tue, 1),
            Some(date(2026, 7, 7)) // 1st Tuesday of July
        );
        assert_eq!(
            occurrence_date(first, "monthly", Weekday::Tue, 2),
            Some(date(2026, 8, 4)) // 1st Tuesday of August
        );
    }

    #[test]
    fn monthly_clamps_when_the_ordinal_weekday_does_not_exist() {
        // 2026-01-30 is the 5th Friday of January 2026.
        let first = date(2026, 1, 30);
        assert_eq!(first.weekday(), Weekday::Fri);
        // February 2026 has only 4 Fridays (2026 is not a leap year, Feb has
        // 28 days) — clamp to the last (4th) Friday rather than skip.
        let next = occurrence_date(first, "monthly", Weekday::Fri, 1).unwrap();
        assert_eq!(next, date(2026, 2, 27));
        assert_eq!(next.weekday(), Weekday::Fri);
    }

    #[test]
    fn yearly_keeps_month_and_ordinal_weekday() {
        let first = date(2026, 3, 10); // 2nd Tuesday of March
        assert_eq!(first.weekday(), Weekday::Tue);
        assert_eq!(
            occurrence_date(first, "yearly", Weekday::Tue, 1),
            Some(date(2027, 3, 9)) // 2nd Tuesday of March 2027
        );
    }

    #[test]
    fn count_through_counts_first_as_one() {
        let first = date(2026, 6, 2);
        // Same day as first → just the first occurrence.
        assert_eq!(
            count_occurrences_through(first, "weekly", Weekday::Tue, first),
            1
        );
    }

    #[test]
    fn count_through_is_zero_when_end_precedes_first() {
        let first = date(2026, 6, 2);
        let end = date(2026, 6, 1);
        assert_eq!(
            count_occurrences_through(first, "weekly", Weekday::Tue, end),
            0
        );
    }

    #[test]
    fn count_through_matches_weekly_span() {
        let first = date(2026, 1, 6); // a Tuesday
        // 4 weekly occurrences: Jan 6, 13, 20, 27.
        let end = date(2026, 1, 27);
        assert_eq!(
            count_occurrences_through(first, "weekly", Weekday::Tue, end),
            4
        );
    }

    #[test]
    fn series_status_transitions() {
        assert!(series_status_transition_allowed("active", "paused"));
        assert!(series_status_transition_allowed("generating", "paused"));
        assert!(series_status_transition_allowed("paused", "active"));
        assert!(series_status_transition_allowed("active", "ended"));
        assert!(series_status_transition_allowed("generating", "ended"));
        assert!(series_status_transition_allowed("paused", "ended"));

        assert!(!series_status_transition_allowed("ended", "ended"));
        assert!(!series_status_transition_allowed("ended", "paused"));
        assert!(!series_status_transition_allowed("ended", "active"));
        assert!(!series_status_transition_allowed("active", "active"));
        assert!(!series_status_transition_allowed("paused", "paused"));
        assert!(!series_status_transition_allowed("active", "generating"));
    }

    #[test]
    fn occurrence_starts_at_keeps_the_first_occurrences_time_of_day() {
        let first = "2026-06-02T18:30:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();
        let next = occurrence_starts_at(first, chrono_tz::UTC, "weekly", Weekday::Tue, 1).unwrap();
        assert_eq!(
            next,
            "2026-06-09T18:30:00Z"
                .parse::<chrono::DateTime<chrono::Utc>>()
                .unwrap()
        );
    }

    #[test]
    fn occurrence_starts_at_is_none_for_an_unrecognised_frequency() {
        let first = "2026-06-02T18:30:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();
        assert_eq!(
            occurrence_starts_at(first, chrono_tz::UTC, "biweekly", Weekday::Tue, 1),
            None
        );
    }

    #[test]
    fn occurrence_starts_at_keeps_local_wall_clock_time_across_dst_fall_back() {
        // "Monday night football", weekly, 19:00 Europe/London — first
        // occurrence 2026-10-19 (BST, UTC+1, so 18:00 UTC); UK clocks go
        // back on 2026-10-25, so the occurrence on 2026-10-26 should still
        // read as 19:00 *local* (now GMT, UTC+0 -> 19:00 UTC), not 18:00 UTC
        // (which would read back as 18:00 local, an hour early).
        let first = "2026-10-19T18:00:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();
        let london: chrono_tz::Tz = "Europe/London".parse().unwrap();
        let next = occurrence_starts_at(first, london, "weekly", Weekday::Mon, 1).unwrap();
        assert_eq!(
            next,
            "2026-10-26T19:00:00Z"
                .parse::<chrono::DateTime<chrono::Utc>>()
                .unwrap()
        );
    }

    #[test]
    fn occurrence_starts_at_keeps_local_wall_clock_time_across_dst_spring_forward() {
        // US clocks go forward on 2027-03-14; the occurrence that would fall
        // the week before, at 19:00 local on Monday 2027-03-08 (EST, UTC-5
        // -> 2027-03-09T00:00:00Z), should land the week after still at
        // 19:00 local on Monday 2027-03-15 (now EDT, UTC-4 ->
        // 2027-03-15T23:00:00Z), not at the same UTC time-of-day (which
        // would read back as 18:00 local, an hour early).
        let first = "2027-03-09T00:00:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();
        let ny: chrono_tz::Tz = "America/New_York".parse().unwrap();
        let next = occurrence_starts_at(first, ny, "weekly", Weekday::Mon, 1).unwrap();
        assert_eq!(
            next,
            "2027-03-15T23:00:00Z"
                .parse::<chrono::DateTime<chrono::Utc>>()
                .unwrap()
        );
    }

    #[test]
    fn with_time_of_day_keeps_the_anchor_date_and_takes_the_local_time() {
        let london: chrono_tz::Tz = "Europe/London".parse().unwrap();
        let utc = |s: &str| s.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        // Anchored at 19:00 BST; a later, GMT occurrence moved to 20:30.
        let moved = with_time_of_day(
            utc("2026-10-19T18:00:00Z"),
            utc("2026-11-02T20:30:00Z"),
            london,
        );
        assert_eq!(moved, utc("2026-10-19T19:30:00Z"));
        // Later occurrences follow the new wall-clock time on both sides of
        // the DST change.
        assert_eq!(
            occurrence_starts_at(moved, london, "weekly", Weekday::Mon, 3),
            Some(utc("2026-11-09T20:30:00Z"))
        );
    }

    #[test]
    fn weekday_from_sunday_index_matches_convention() {
        assert_eq!(weekday_from_sunday_index(0), Some(Weekday::Sun));
        assert_eq!(weekday_from_sunday_index(1), Some(Weekday::Mon));
        assert_eq!(weekday_from_sunday_index(6), Some(Weekday::Sat));
        assert_eq!(weekday_from_sunday_index(7), None);
    }

    #[test]
    fn count_through_caps_without_looping_forever() {
        let first = date(2000, 1, 1);
        let far_future = date(9999, 1, 1);
        let count = count_occurrences_through(first, "weekly", first.weekday(), far_future);
        assert_eq!(count, COUNT_THROUGH_ITERATION_CAP + 1);
    }
}
