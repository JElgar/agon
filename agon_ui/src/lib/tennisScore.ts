import type { components } from '@/types/api'
import { tennisScoredFormat, type TennisFormat } from '@/lib/matchFormat'
import { rallyScoreFrom } from '@/lib/rallyScore'

type Score = components['schemas']['Score']

/** A tennis or padel score: the two have the same shape. */
export type TennisScore = Extract<Score, { type: 'Tennis' | 'Padel' }>

/** A match's score narrowed to tennis or padel; `null` for any other score or
 *  none yet. */
export function tennisScoreFrom(score: Score | null | undefined): TennisScore | null {
  return score?.type === 'Tennis' || score?.type === 'Padel' ? score : null
}

const GAME_POINT_LABELS = ['0', '15', '30', '40']

/**
 * What a side's points read as on the scoreboard. A tiebreak shows raw
 * counts. In a normal game, points beyond 40 are deuce (`40`) and advantage
 * (`Ad`); with no-ad scoring the game ends at the next point after 3-3, so
 * both sides just read `40`.
 */
export function gamePointLabel(
  mine: number,
  theirs: number,
  opts: { tiebreak: boolean; noAd: boolean },
): string {
  if (opts.tiebreak) return String(mine)
  if (mine < 3 || theirs < 3) return GAME_POINT_LABELS[Math.min(mine, 3)]
  if (opts.noAd || mine === theirs) return '40'
  return mine > theirs ? 'Ad' : '40'
}

/** Sets won by `sideId`. */
export function setsWon(score: TennisScore | null, sideId: string | undefined): number {
  return (sideId && score?.sets_won[sideId]) || 0
}

/** Games `sideId` has in set `index`, 0 before it has any. */
export function gamesIn(score: TennisScore | null, sideId: string | undefined, index: number): number {
  return (sideId && score?.sets[sideId]?.[index]) || 0
}

/** How many set columns the scoreboard shows: sets played, plus the one in
 *  progress, and at least one before the first point. */
export function setColumns(score: TennisScore | null): number {
  if (!score) return 1
  return Math.max(1, ...Object.values(score.sets).map((games) => games.length))
}

/** "Best of three" / "Best of five" for the format's sets-to-win. */
export function formatSummary(format: TennisFormat): string {
  return `Best of ${format.sets_to_win * 2 - 1} sets`
}

/** What a live racket sport's feed tile shows beside its sets: tennis's and
 *  padel's current game points, and who is serving when the score says. */
export function racketLiveExtras(
  score: Score,
  sideA: string | undefined,
  sideB: string | undefined,
  format: unknown,
): { points?: Record<string, string>; servingSideId?: string } | undefined {
  if (score.type !== 'Tennis' && score.type !== 'Padel') return { servingSideId: rallyScoreFrom(score)?.server_side_id }
  if (!sideA || !sideB) return undefined
  const a = score.game_points[sideA] ?? 0
  const b = score.game_points[sideB] ?? 0
  const opts = { tiebreak: score.tiebreak, noAd: tennisScoredFormat(score.type === 'Padel' ? 'padel' : 'tennis', format).no_ad }
  return {
    points: { [sideA]: gamePointLabel(a, b, opts), [sideB]: gamePointLabel(b, a, opts) },
    servingSideId: score.server_side_id,
  }
}
