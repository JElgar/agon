import type { components } from '@/types/api'
import type { TennisFormat } from '@/lib/matchFormat'

type Score = components['schemas']['Score']

export type TennisScore = Extract<Score, { type: 'Tennis' }>

/** A match's score narrowed to tennis; `null` for any other score or none yet. */
export function tennisScoreFrom(score: Score | null | undefined): TennisScore | null {
  return score && score.type === 'Tennis' ? score : null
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
