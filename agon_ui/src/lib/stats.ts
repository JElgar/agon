import type { components } from '@/types/api'
import type { MatchType } from '@/lib/sports'

export type UserSummary = components['schemas']['UserSummary']
export type UserRecord = components['schemas']['UserRecord']
export type BestFigure = components['schemas']['BestFigure']

/** A win/draw/loss tally with the counts the stats UI shows. */
export interface PlayerRecord {
  matches_played: number
  wins: number
  draws: number
  losses: number
  /** `null` when no confirmed matches have been played yet — display as
   *  "-", not 0%. */
  win_percentage: number | null
}

/** A summary's W/D/L tally as a [`PlayerRecord`]. */
export function playerRecord(record: UserRecord): PlayerRecord {
  return {
    matches_played: record.played,
    wins: record.won,
    draws: record.drawn,
    losses: record.lost,
    win_percentage: record.played > 0 ? (record.won / record.played) * 100 : null,
  }
}

/** One sport the user has played, with their record in it. */
export interface SportStatsEntry {
  sport: MatchType
  stats: PlayerRecord
}

/** Sports played, most-active first (the API already orders them). */
export function sortedByActivity(summary: UserSummary): SportStatsEntry[] {
  return summary.sports
    .filter((s) => s.record.played > 0)
    .map((s) => ({ sport: s.sport, stats: playerRecord(s.record) }))
    .sort((a, b) => b.stats.matches_played - a.stats.matches_played)
}

/** Total matches played across all sports. */
export function totalMatches(summary: UserSummary): number {
  return summary.overall.played
}

/** Total wins across all sports. */
export function totalWins(summary: UserSummary): number {
  return summary.overall.won
}

/**
 * Overall win rate (0–100) across all sports. Returns `null` when no
 * confirmed matches have been played (nothing to divide by).
 */
export function overallWinRate(summary: UserSummary): number | null {
  return playerRecord(summary.overall).win_percentage
}

/**
 * Format a 0–100 win percentage for display, e.g. 58.3 → "58%". `null`/
 * `undefined` (no confirmed matches yet) renders as "-", not "0%".
 */
export function formatWinRate(pct: number | null | undefined): string {
  if (pct == null) return '-'
  return `${Math.round(pct)}%`
}
