import type { components } from '@/types/api'
import { Button } from '@/components/ui/button'
import { RacketLiveScoring, racketSides, type RacketScoreRow } from '@/components/agon/live/RacketLiveScoring'
import { useAppendRallyEvent } from '@/hooks/useLiveScore'
import { useMatchScore } from '@/hooks/useMatchScore'
import { rallyFormat, rallyFormatSummary } from '@/lib/matchFormat'
import { hasPoints, rallyRow, rallyScoreFrom, type RallySport } from '@/lib/rallyScore'
import { headlineBySide } from '@/lib/score'

type Match = components['schemas']['Match']

/** The most finished games the scoreboard has room for beside the names. */
const MAX_GAME_COLUMNS = 5

/**
 * Live scoring for badminton, squash and table tennis at
 * `/matches/:matchId/live` (dispatched from `LiveScoringPage`).
 */
export function RallyLiveScoringPage({ match, sport }: { match: Match; sport: RallySport }) {
  const scoreQuery = useMatchScore(match.id, { refetchInterval: 15_000 })
  const append = useAppendRallyEvent(match.id, sport)
  const score = rallyScoreFrom(scoreQuery.data)
  const sides = racketSides(match)
  const format = rallyFormat(sport, match.format)
  const started = hasPoints(score)
  const gamesWon = score ? headlineBySide(score) : {}
  const [wonA, wonB] = sides.map(({ id }) => gamesWon[id ?? ''] ?? 0)
  // Table tennis works out every server from who served first.
  const asksWhoServesFirst = sport === 'TableTennis' && !scoreQuery.isPending && !score?.opening_serve

  const row = (index: number): RacketScoreRow => {
    const { games, points } = rallyRow(score, sides[index].id)
    return {
      sets: games.slice(-MAX_GAME_COLUMNS),
      points: String(score?.winner_side_id ? [wonA, wonB][index] : points),
      serving: !!score?.server_side_id && score.server_side_id === sides[index].id,
    }
  }

  return (
    <RacketLiveScoring
      match={match}
      subtitle={rallyFormatSummary(format)}
      rows={[row(0), row(1)]}
      winnerSideId={score?.winner_side_id}
      started={started}
      openEnded={!format.games_to_win}
      note={format.games_to_win ? undefined : `Games won: ${wonA}–${wonB}`}
      append={append}
      onPoint={(sideId) => append.mutate({ kind: 'Point', side_id: sideId })}
    >
      {asksWhoServesFirst && (
        <div className="flex flex-col gap-3 rounded-xl border bg-card px-4 py-3">
          <span className="text-sm font-medium">{started ? 'Who served first?' : 'Who serves first?'}</span>
          <div className="grid grid-cols-2 gap-3">
            {sides.map(({ id, name }, index) => {
              const receiverId = sides[1 - index].id
              return (
                <Button
                  key={index}
                  variant="outline"
                  className="min-w-0"
                  disabled={append.isPending || !id || !receiverId}
                  onClick={() =>
                    id &&
                    receiverId &&
                    append.mutate({ kind: 'OpeningServe', serving_side_id: id, receiving_side_id: receiverId })
                  }
                >
                  <span className="truncate">{name}</span>
                </Button>
              )
            })}
          </div>
        </div>
      )}
    </RacketLiveScoring>
  )
}
