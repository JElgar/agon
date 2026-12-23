import type { components } from '@/types/api'
import { RacketLiveScoring, racketSides, type RacketScoreRow } from '@/components/agon/live/RacketLiveScoring'
import { useAppendRallyEvent } from '@/hooks/useLiveScore'
import { useMatchScore } from '@/hooks/useMatchScore'
import { rallyFormat, rallyFormatSummary } from '@/lib/matchFormat'
import { rallyRow, rallyScoreFrom, type RallySport } from '@/lib/rallyScore'

type Match = components['schemas']['Match']

/**
 * Live scoring for badminton, squash and table tennis at
 * `/matches/:matchId/live` (dispatched from `LiveScoringPage`).
 */
export function RallyLiveScoringPage({ match, sport }: { match: Match; sport: RallySport }) {
  const scoreQuery = useMatchScore(match.id, { refetchInterval: 15_000 })
  const append = useAppendRallyEvent(match.id, sport)
  const score = rallyScoreFrom(scoreQuery.data)
  const sides = racketSides(match)

  const row = (index: number): RacketScoreRow => {
    const { games, points, gamesWon } = rallyRow(score, sides[index].id)
    return {
      sets: games,
      points: String(score?.winner_side_id ? gamesWon : points),
      serving: !!score?.server_side_id && score.server_side_id === sides[index].id,
    }
  }

  return (
    <RacketLiveScoring
      match={match}
      subtitle={rallyFormatSummary(rallyFormat(sport, match.format))}
      rows={[row(0), row(1)]}
      winnerSideId={score?.winner_side_id}
      started={(score?.points.length ?? 0) > 0}
      append={append}
      onPoint={(sideId) => append.mutate({ kind: 'Point', side_id: sideId })}
    />
  )
}
