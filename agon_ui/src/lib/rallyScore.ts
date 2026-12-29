import type { components } from '@/types/api'
import type { RallyFormat } from '@/lib/matchFormat'

type Score = components['schemas']['Score']
type MatchType = components['schemas']['MatchType']

/** The sports where every rally scores a point, as the API's unions name them. */
export type RallySport = RallyFormat['sport']

export type RallyScore = Extract<Score, { type: RallySport }>

/** A match type's name in the `Score`, format and live event unions, or `null`
 *  when it isn't scored by the rally. */
export function rallySport(matchType: MatchType): RallySport | null {
  switch (matchType) {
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

/** A match's score narrowed to a rally sport; `null` for any other score or
 *  none yet. */
export function rallyScoreFrom(score: Score | null | undefined): RallyScore | null {
  switch (score?.type) {
    case 'Badminton':
    case 'Squash':
    case 'TableTennis':
      return score
    default:
      return null
  }
}

/** How many games are finished. The last one is still being played, or was left
 *  unfinished, unless a side has won the match. */
export function finishedGames(score: RallyScore): number {
  const played = Math.max(0, ...Object.values(score.games).map((games) => games.length))
  return score.winner_side_id ? played : Math.max(0, played - 1)
}

/** Whether a point has been scored. */
export function hasPoints(score: RallyScore | null): boolean {
  return !!score && Object.values(score.games).some((games) => games.some((points) => points > 0))
}

/** One side's finished games, and its points in the game in progress. */
export function rallyRow(score: RallyScore | null, sideId: string | undefined): { games: number[]; points: number } {
  if (!score || !sideId) return { games: [], points: 0 }
  const finished = finishedGames(score)
  const games = score.games[sideId] ?? []
  return {
    games: Array.from({ length: finished }, (_, i) => games[i] ?? 0),
    points: games[finished] ?? 0,
  }
}
