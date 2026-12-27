import { useState } from 'react'
import type { components } from '@/types/api'
import { Button } from '@/components/ui/button'
import { RacketLiveScoring, racketSides, type RacketScoreRow } from '@/components/agon/live/RacketLiveScoring'
import { useAppendRallyEvent } from '@/hooks/useLiveScore'
import { useMatchScore } from '@/hooks/useMatchScore'
import { rallyFormat, rallyFormatSummary } from '@/lib/matchFormat'
import { finishedGames, hasPoints, rallyRow, rallyScoreFrom, type RallySport } from '@/lib/rallyScore'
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

  // Before a game's first point the scorer can say who serves it. It is saved
  // with that point, so it only changes afterwards by undoing the point.
  const game = score ? finishedGames(score) : 0
  const gameStarted = sides.some(({ id }) => rallyRow(score, id).points > 0)
  const [picked, setPicked] = useState<{ game: number; index: number } | null>(null)
  const nextIndex = score?.next_serve ? sides.findIndex(({ id }) => id === score.next_serve?.serving_side_id) : -1
  const serverIndex = !gameStarted && picked?.game === game ? picked.index : nextIndex
  const server = sides[serverIndex]?.id
  const receiver = sides[1 - serverIndex]?.id

  const row = (index: number): RacketScoreRow => {
    const { games, points } = rallyRow(score, sides[index].id)
    return {
      sets: games.slice(-MAX_GAME_COLUMNS),
      points: String(score?.winner_side_id ? [wonA, wonB][index] : points),
      serving: !score?.winner_side_id && index === serverIndex,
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
      canScore={!scoreQuery.isPending && !!server && !!receiver}
      onPoint={(sideId) => {
        if (!server || !receiver) return
        append.mutate({
          kind: 'Point',
          side_id: sideId,
          serve: { serving_side_id: server, receiving_side_id: receiver },
        })
      }}
      beforePoints={
        !gameStarted &&
        !scoreQuery.isPending && (
          <div className="flex flex-col gap-3 rounded-xl border bg-card px-4 py-3">
            <span id="first-server" className="text-sm font-medium">
              {started ? 'Who serves first this game?' : 'Who serves first?'}
            </span>
            <div role="group" aria-labelledby="first-server" className="grid grid-cols-2 gap-3">
              {sides.map(({ id, name }, index) => (
                <Button
                  key={index}
                  variant={index === serverIndex ? 'default' : 'outline'}
                  aria-pressed={index === serverIndex}
                  className="min-w-0"
                  disabled={append.isPending || !id}
                  onClick={() => setPicked({ game, index })}
                >
                  <span className="truncate">{name}</span>
                </Button>
              ))}
            </div>
          </div>
        )
      }
    />
  )
}
