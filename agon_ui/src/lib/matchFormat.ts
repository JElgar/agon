import type { components } from '@/types/api'

export type MatchFormat = components['schemas']['MatchFormat']
export type FootballFormat = components['schemas']['FootballFormat']
export type CricketFormat = components['schemas']['CricketFormat']
export type NetballFormat = components['schemas']['NetballFormat']
export type TennisFormat = components['schemas']['TennisFormat']
export type PadelFormat = components['schemas']['PadelFormat']
/** A format of a sport where every rally scores a point. */
export type RallyFormat = Extract<MatchFormat, { sport: 'Badminton' | 'Squash' | 'TableTennis' }>

/**
 * App-side defaults for an unconfigured match — the backend stores `format`
 * as `None` until someone sets one (see `agon_service::match_format`), so a
 * default change here reaches every match that never customized it, rather
 * than being baked in permanently at creation time.
 */
export const DEFAULT_FOOTBALL_FORMAT: FootballFormat = {
  half_length_minutes: 45,
  num_halves: 2,
  extra_time: false,
  extra_time_half_length_minutes: undefined,
  penalties: false,
}

/** T20-style defaults — the most common casual/club format. */
export const DEFAULT_CRICKET_FORMAT: CricketFormat = {
  overs_per_innings: 20,
  innings_per_side: 1,
  balls_per_over: 6,
  no_ball_penalty_runs: 1,
  wide_penalty_runs: 1,
  wide_is_extra_ball: true,
  no_ball_is_extra_ball: true,
  free_hit_after_no_ball: true,
}

/** Standard 4×15-minute-quarters defaults — the most common club format. */
export const DEFAULT_NETBALL_FORMAT: NetballFormat = {
  num_quarters: 4,
  quarter_length_minutes: 15,
  two_point_zone: false,
  extra_time: false,
}

/** Best of three sets, advantage scoring, a 7-point tiebreak at 6-6. */
export const DEFAULT_TENNIS_FORMAT: TennisFormat = {
  sets_to_win: 2,
  games_per_set: 6,
  no_ad: false,
  tiebreak_points: 7,
  final_set_match_tiebreak: false,
  match_tiebreak_points: 10,
}

/** Best of three sets with a golden point, a 7-point tiebreak at 6-6. */
export const DEFAULT_PADEL_FORMAT: PadelFormat = { ...DEFAULT_TENNIS_FORMAT, no_ad: true }

/** Best of three to 21 (30 caps a long game). */
const DEFAULT_BADMINTON_FORMAT: RallyFormat = {
  sport: 'Badminton',
  games_to_win: 2,
  points_per_game: 21,
  point_cap: 30,
}

/** Best of five to 11. */
const DEFAULT_SQUASH_FORMAT: RallyFormat = { sport: 'Squash', games_to_win: 3, points_per_game: 11 }

/** Best of five to 11. */
const DEFAULT_TABLE_TENNIS_FORMAT: RallyFormat = {
  sport: 'TableTennis',
  games_to_win: 3,
  points_per_game: 11,
}

// `Match.format`'s generated type erases the union discriminant (same quirk
// as `Invitation.kind` in `lib/members.ts` — openapi-typescript widens a
// union nested inside an object to `Omit<Union, "sport"> & unknown`, so
// `.sport` doesn't narrow). Accept the loose field shape and cast back to
// the real union, same fix as there.

/** The football format to use — the match's own if set for football, else
 *  the app default. Never returns a cricket format by mistake. */
export function footballFormat(format: unknown): FootballFormat {
  const fmt = format as MatchFormat | null | undefined
  if (fmt && fmt.sport === 'Football') return fmt
  return DEFAULT_FOOTBALL_FORMAT
}

/** The cricket format to use — the match's own if set for cricket, else the
 *  app default. */
export function cricketFormat(format: unknown): CricketFormat {
  const fmt = format as MatchFormat | null | undefined
  if (fmt && fmt.sport === 'Cricket') return fmt
  return DEFAULT_CRICKET_FORMAT
}

/** "20 overs" / "Unlimited overs" for a cricket format summary. */
export function oversLimitLabel(fmt: CricketFormat): string {
  return fmt.overs_per_innings ? `${fmt.overs_per_innings} overs` : 'Unlimited overs'
}

/** Short cricket format tag for a feed card's subtitle line, e.g. "T20" —
 *  matches the "Agon redesign" canvas's cricket tiles ("Cricket · T20 · ...").
 *  Falls back to a bare overs count for a length that has no common
 *  nickname, or "Test" for an unlimited/multi-innings format. */
export function cricketFormatLabel(fmt: CricketFormat): string {
  if (fmt.innings_per_side > 1) return 'Test'
  switch (fmt.overs_per_innings) {
    case 5:
      return 'T5'
    case 10:
      return 'T10'
    case 20:
      return 'T20'
    case 50:
      return 'ODI'
    default:
      return fmt.overs_per_innings ? `${fmt.overs_per_innings} overs` : 'Unlimited overs'
  }
}

/** The netball format to use — the match's own if set for netball, else the
 *  app default. */
export function netballFormat(format: unknown): NetballFormat {
  const fmt = format as MatchFormat | null | undefined
  if (fmt && fmt.sport === 'Netball') return fmt
  return DEFAULT_NETBALL_FORMAT
}

/** The padel format to use — the match's own if set for padel, else the app
 *  default. */
export function padelFormat(format: unknown): PadelFormat {
  const fmt = format as MatchFormat | null | undefined
  if (fmt && fmt.sport === 'Padel') return fmt
  return DEFAULT_PADEL_FORMAT
}

/** The format of a tennis or padel match, which are scored the same way: its
 *  own if set for that sport, else the app default. */
export function tennisScoredFormat(sport: 'tennis' | 'padel', format: unknown): TennisFormat {
  if (sport === 'padel') return padelFormat(format)
  const fmt = format as MatchFormat | null | undefined
  if (fmt && fmt.sport === 'Tennis') return fmt
  return DEFAULT_TENNIS_FORMAT
}

/** The format of a badminton, squash or table tennis match: its own if set
 *  for that sport, else the app default. */
export function rallyFormat(sport: RallyFormat['sport'], format: unknown): RallyFormat {
  const fmt = format as MatchFormat | null | undefined
  switch (sport) {
    case 'Badminton':
      return fmt?.sport === 'Badminton' ? fmt : DEFAULT_BADMINTON_FORMAT
    case 'Squash':
      return fmt?.sport === 'Squash' ? fmt : DEFAULT_SQUASH_FORMAT
    case 'TableTennis':
      return fmt?.sport === 'TableTennis' ? fmt : DEFAULT_TABLE_TENNIS_FORMAT
  }
}

/** "Best of 3 games to 21", or "Games to 21, no limit". */
export function rallyFormatSummary(format: RallyFormat): string {
  if (!format.games_to_win) return `Games to ${format.points_per_game}, no limit`
  return `Best of ${format.games_to_win * 2 - 1} games to ${format.points_per_game}`
}
