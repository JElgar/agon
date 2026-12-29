import { useState } from 'react'
import type { components } from '@/types/api'
import { Button } from '@/components/ui/button'
import { RacketLiveScoring, racketSides, type RacketScoreRow } from '@/components/agon/live/RacketLiveScoring'
import { useAppendRacketEvent } from '@/hooks/useLiveScore'
import { useMatchScore } from '@/hooks/useMatchScore'
import {
  decidingPointLabel,
  finishedGames,
  gamePointLabel,
  gameRow,
  gamesInSet,
  hasPoints,
  hasSets,
  isSingleGame,
  racketFormat,
  racketFormatSummary,
  racketScoreFrom,
  setsWon,
  type RacketSport,
} from '@/lib/racket'
import { headlineBySide } from '@/lib/score'

type Match = components['schemas']['Match']

/** The most finished games the scoreboard has room for beside the names. */
const MAX_GAME_COLUMNS = 5

/**
 * Live scoring for a racket sport's match at `/matches/:matchId/live`
 * (dispatched from `LiveScoringPage`): points, who serves where the sport
 * follows it, and faults on the first serve in tennis and padel.
 */
export function RacketLiveScoringPage({ match, sport }: { match: Match; sport: RacketSport }) {
  const scoreQuery = useMatchScore(match.id, { refetchInterval: 15_000 })
  const append = useAppendRacketEvent(match, sport)
  const score = racketScoreFrom(scoreQuery.data)
  const format = racketFormat(sport, match.format)
  const sides = racketSides(match)
  const started = hasPoints(score)

  const inSets = hasSets(format)
  const singleGame = isSingleGame(format)
  const faults = sport === 'Tennis' || sport === 'Padel'
  // Sports without faults follow the server from one rally to the next.
  const tracksServer = !faults && !inSets

  const gamesWon = score ? headlineBySide(score) : {}
  const [wonA, wonB] = sides.map(({ id }) => gamesWon[id ?? ''] ?? 0)
  const points = sides.map(({ id }) =>
    inSets ? (score?.game_points[id ?? ''] ?? 0) : gameRow(score, id).points,
  )

  // Before a game's first point the scorer can say who serves it. It is saved
  // with that point, so it only changes afterwards by undoing the point.
  const game = score && !inSets ? finishedGames(score) : 0
  const gameStarted = points.some((p) => p > 0)
  const [picked, setPicked] = useState<{ game: number; index: number } | null>(null)
  const nextIndex = score?.server_side_id ? sides.findIndex(({ id }) => id === score.server_side_id) : -1
  const serverIndex = tracksServer && !gameStarted && picked?.game === game ? picked.index : nextIndex
  const server = tracksServer ? sides[serverIndex]?.id : undefined
  const receiverId = faults && score?.second_serve && serverIndex >= 0 ? sides[1 - serverIndex].id : undefined

  const row = (index: number): RacketScoreRow => {
    const { id } = sides[index]
    const winner = !!score?.winner_side_id
    const label = gamePointLabel(points[index], points[1 - index], format, !!score?.tiebreak)
    let columns: number[] = []
    if (inSets) {
      const count = Math.max(1, ...Object.values(score?.sets ?? {}).map((games) => games.length))
      columns = Array.from({ length: count }, (_, set) => gamesInSet(score, id, set))
    } else if (!singleGame) {
      columns = gameRow(score, id).games.slice(-MAX_GAME_COLUMNS)
    }
    // Once the match is won the badge shows its result.
    const result = inSets ? setsWon(score, id) : singleGame ? (score?.games[id ?? '']?.[0] ?? 0) : [wonA, wonB][index]
    return {
      sets: columns,
      points: winner ? String(result) : label,
      serving: !winner && (tracksServer || !!score?.second_serve) && index === serverIndex,
    }
  }

  const deciding = decidingPointLabel(points[0], points[1], format)
  const openEnded = inSets ? !format.sets_to_win : !format.games_to_win
  const note = score?.tiebreak
    ? 'Tiebreak'
    : (deciding ?? (!inSets && openEnded ? `Games won: ${wonA}–${wonB}` : undefined))

  return (
    <RacketLiveScoring
      match={match}
      subtitle={`${racketFormatSummary(format)} · point by point`}
      rows={[row(0), row(1)]}
      winnerSideId={score?.winner_side_id}
      started={started}
      openEnded={openEnded}
      note={note}
      append={append}
      canScore={!tracksServer || (!scoreQuery.isPending && !!server)}
      onPoint={(sideId) => append.mutate({ kind: 'Point', side_id: sideId, server_side_id: server })}
      beforePoints={
        tracksServer &&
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
    >
      {!faults ? null : receiverId ? (
        <div className="flex items-center justify-between gap-3 rounded-xl border bg-card px-4 py-3">
          <span className="text-sm font-medium">Second serve · {sides[serverIndex].name}</span>
          <Button
            variant="outline"
            size="sm"
            disabled={append.isPending}
            onClick={() => append.mutate({ kind: 'Point', side_id: receiverId, point_kind: 'double_fault' })}
          >
            Double fault
          </Button>
        </div>
      ) : (
        <div className="grid grid-cols-2 gap-3">
          {sides.map(({ id, name }, index) => (
            <Button
              key={index}
              variant="outline"
              className="h-auto min-h-9 min-w-0 whitespace-normal py-2"
              disabled={append.isPending || !id}
              onClick={() => id && append.mutate({ kind: 'Fault', side_id: id })}
            >
              Fault · {name}
            </Button>
          ))}
        </div>
      )}
    </RacketLiveScoring>
  )
}
