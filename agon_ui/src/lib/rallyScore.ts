import type { components } from '@/types/api'

type Score = components['schemas']['Score']

/** A score of a sport where every rally scores a point. */
export type RallyScore = Extract<Score, { type: 'Badminton' | 'Squash' | 'TableTennis' }>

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
