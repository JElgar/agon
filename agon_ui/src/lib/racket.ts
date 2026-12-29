import type { components } from '@/types/api'
import { sportLabel, type MatchType } from '@/lib/sports'

type Score = components['schemas']['Score']
type MatchFormat = components['schemas']['MatchFormat']

/** The racket sports, as the API's score, format and live event unions name
 *  them. They share one format, score and scoring rules. */
export type RacketSport = 'Tennis' | 'Padel' | 'Badminton' | 'Squash' | 'TableTennis'

export type RacketScore = Extract<Score, { type: RacketSport }>

export type RacketFormat = components['schemas']['TennisFormat']

const TENNIS: RacketFormat = {
  points_per_game: 4,
  games_per_set: 6,
  sets_to_win: 2,
  tiebreak_points: 7,
  final_set_match_tiebreak: false,
  match_tiebreak_points: 10,
}

/** A format of games to a number of points, with no sets. */
function games(points: number, gamesToWin: number | undefined, cap?: number): RacketFormat {
  return {
    ...TENNIS,
    points_per_game: points,
    point_cap: cap,
    games_to_win: gamesToWin,
    games_per_set: undefined,
    sets_to_win: undefined,
  }
}

/**
 * What a match without a format of its own is scored by (see
 * `agon_core::racket`): tennis in sets with advantage, padel the same with a
 * golden point, badminton best of 3 to 21 (capped at 30), squash and table
 * tennis best of 5 to 11.
 */
export const DEFAULT_RACKET_FORMATS: Record<RacketSport, RacketFormat> = {
  Tennis: TENNIS,
  Padel: { ...TENNIS, point_cap: 4 },
  Badminton: games(21, 2, 30),
  Squash: games(11, 3),
  TableTennis: games(11, 3),
}

/** A match type's name in the API's unions, or `null` when it isn't a racket
 *  sport. */
export function racketSport(matchType: MatchType): RacketSport | null {
  switch (matchType) {
    case 'tennis':
      return 'Tennis'
    case 'padel':
      return 'Padel'
    case 'badminton':
      return 'Badminton'
    case 'squash':
      return 'Squash'
    case 'table_tennis':
      return 'TableTennis'
    default:
      return null
  }
}

/** A match's score narrowed to a racket sport; `null` for any other score or
 *  none yet. A result typed in by hand is a `Sets` score, so not one. */
export function racketScoreFrom(score: Score | null | undefined): RacketScore | null {
  switch (score?.type) {
    case 'Tennis':
    case 'Padel':
    case 'Badminton':
    case 'Squash':
    case 'TableTennis':
      return score
    default:
      return null
  }
}

/** A racket sport's format: the match's own if set for that sport, else the
 *  sport's default. */
export function racketFormat(sport: RacketSport, format: unknown): RacketFormat {
  const own = format as MatchFormat | null | undefined
  return own && own.sport === sport ? (own as RacketFormat) : DEFAULT_RACKET_FORMATS[sport]
}

export function hasSets(format: RacketFormat): boolean {
  return !!format.games_per_set
}

/** Whether the whole match is one game, so its points are the result. */
export function isSingleGame(format: RacketFormat): boolean {
  return !hasSets(format) && format.games_to_win === 1
}

const TENNIS_LABELS = ['0', '15', '30', '40']

/**
 * What a side's points in the game in progress read as. A game to 4 points is
 * a tennis game, read as 15, 30, 40 and advantage (`Ad`). Any other game, and
 * a tiebreak, shows plain numbers.
 */
export function gamePointLabel(mine: number, theirs: number, format: RacketFormat, tiebreak = false): string {
  if (tiebreak || format.points_per_game !== 4) return String(mine)
  if (mine < 3 || theirs < 3) return TENNIS_LABELS[Math.min(mine, 3)]
  // With a golden point the next point after 3-3 takes the game.
  if (format.point_cap === 4 || mine === theirs) return '40'
  return mine > theirs ? 'Ad' : '40'
}

/** The name of the point that takes the game whoever wins it, when a tennis
 *  game is at one. */
export function decidingPointLabel(mine: number, theirs: number, format: RacketFormat): string | undefined {
  const cap = format.point_cap
  if (format.points_per_game !== 4 || !cap || mine !== cap - 1 || theirs !== cap - 1) return undefined
  return cap === 4 ? 'Golden point' : 'Star point'
}

/** "Best of 3 sets", "First to 7 points" or "Games to 21, no limit". */
export function racketFormatSummary(format: RacketFormat): string {
  if (hasSets(format)) {
    if (!format.sets_to_win) return 'Sets, no limit'
    return format.sets_to_win === 1 ? '1 set' : `Best of ${format.sets_to_win * 2 - 1} sets`
  }
  if (!format.games_to_win) return `Games to ${format.points_per_game}, no limit`
  if (format.games_to_win === 1) return `First to ${format.points_per_game} points`
  return `Best of ${format.games_to_win * 2 - 1} games to ${format.points_per_game}`
}

/** "Padel · First to 7 points". */
export function racketSubtitle(matchType: MatchType, format: RacketFormat): string {
  return `${sportLabel(matchType)} · ${racketFormatSummary(format)}`
}

/** Whether the score is in sets, and not in games that make up the match. */
export function scoredInSets(score: RacketScore): boolean {
  return Object.keys(score.sets).length > 0
}

/** How many games of a match without sets are finished. The last one is still
 *  being played, or was left unfinished, unless a side has won the match. */
export function finishedGames(score: RacketScore): number {
  const played = Math.max(0, ...Object.values(score.games).map((points) => points.length))
  return score.winner_side_id ? played : Math.max(0, played - 1)
}

/** Whether a point has been scored. */
export function hasPoints(score: RacketScore | null): boolean {
  if (!score) return false
  return (
    Object.values(score.points_won).some((points) => points > 0) ||
    Object.values(score.games).some((games) => games.some((points) => points > 0))
  )
}

/** Sets won by `sideId`. */
export function setsWon(score: RacketScore | null, sideId: string | undefined): number {
  return (sideId && score?.sets_won[sideId]) || 0
}

/** Games `sideId` has in set `index`, 0 before it has any. */
export function gamesInSet(score: RacketScore | null, sideId: string | undefined, index: number): number {
  return (sideId && score?.sets[sideId]?.[index]) || 0
}

/** One side's finished games, and its points in the game in progress, in a
 *  match without sets. */
export function gameRow(score: RacketScore | null, sideId: string | undefined): { games: number[]; points: number } {
  if (!score || !sideId) return { games: [], points: 0 }
  const finished = finishedGames(score)
  const games = score.games[sideId] ?? []
  return {
    games: Array.from({ length: finished }, (_, i) => games[i] ?? 0),
    points: games[finished] ?? 0,
  }
}

/** What a live racket match's feed tile shows beside its sets: the points of
 *  the game in progress in a set, and who is serving when the score says. */
export function racketLiveExtras(
  score: Score,
  sideA: string | undefined,
  sideB: string | undefined,
  format: unknown,
): { points?: Record<string, string>; servingSideId?: string } | undefined {
  const racket = racketScoreFrom(score)
  if (!racket) return undefined
  const servingSideId = racket.server_side_id
  if (!scoredInSets(racket) || !sideA || !sideB) return { servingSideId }
  const scored = racketFormat(racket.type, format)
  const a = racket.game_points[sideA] ?? 0
  const b = racket.game_points[sideB] ?? 0
  return {
    points: {
      [sideA]: gamePointLabel(a, b, scored, racket.tiebreak),
      [sideB]: gamePointLabel(b, a, scored, racket.tiebreak),
    },
    servingSideId,
  }
}
