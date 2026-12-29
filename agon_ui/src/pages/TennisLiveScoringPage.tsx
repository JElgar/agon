import type { components } from '@/types/api'
import { Button } from '@/components/ui/button'
import { RacketLiveScoring, racketSides, type RacketScoreRow } from '@/components/agon/live/RacketLiveScoring'
import { useAppendTennisEvent } from '@/hooks/useLiveScore'
import { useMatchScore } from '@/hooks/useMatchScore'
import { tennisScoredFormat } from '@/lib/matchFormat'
import { formatSummary, gamePointLabel, gamesIn, setColumns, setsWon, tennisScoreFrom } from '@/lib/tennisScore'

type Match = components['schemas']['Match']

/**
 * Live scoring for a tennis or padel match at `/matches/:matchId/live` (dispatched from
 * `LiveScoringPage`): points, plus faults on the first serve.
 */
export function TennisLiveScoringPage({ match }: { match: Match }) {
  const scoreQuery = useMatchScore(match.id, { refetchInterval: 15_000 })
  const append = useAppendTennisEvent(match)
  const score = tennisScoreFrom(scoreQuery.data)
  const format = tennisScoredFormat(match.match_type === 'padel' ? 'padel' : 'tennis', match.format)
  const sides = racketSides(match)

  const serverIndex = score?.second_serve ? sides.findIndex((s) => s.id === score.server_side_id) : -1
  const receiverId = serverIndex >= 0 ? sides[1 - serverIndex].id : undefined

  // Padel's name for the point that decides a no-ad game at deuce.
  const goldenPoint =
    match.match_type === 'padel' &&
    format.no_ad &&
    sides.every((s) => score?.game_points[s.id ?? ''] === 3)

  const row = (index: number): RacketScoreRow => {
    const points = (i: number) => score?.game_points[sides[i].id ?? ''] ?? 0
    return {
      sets: Array.from({ length: setColumns(score) }, (_, set) => gamesIn(score, sides[index].id, set)),
      points: score?.winner_side_id
        ? String(setsWon(score, sides[index].id))
        : gamePointLabel(points(index), points(1 - index), { tiebreak: !!score?.tiebreak, noAd: format.no_ad }),
      serving: index === serverIndex,
    }
  }

  return (
    <RacketLiveScoring
      match={match}
      subtitle={`${formatSummary(format)} · point by point`}
      rows={[row(0), row(1)]}
      winnerSideId={score?.winner_side_id}
      started={Object.keys(score?.points_won ?? {}).length > 0}
      note={score?.tiebreak ? 'Tiebreak' : goldenPoint ? 'Golden point' : undefined}
      append={append}
      onPoint={(sideId) => append.mutate({ kind: 'Point', side_id: sideId })}
    >
      {serverIndex >= 0 ? (
        <div className="flex items-center justify-between gap-3 rounded-xl border bg-card px-4 py-3">
          <span className="text-sm font-medium">Second serve · {sides[serverIndex].name}</span>
          <Button
            variant="outline"
            size="sm"
            disabled={append.isPending || !receiverId}
            onClick={() =>
              receiverId && append.mutate({ kind: 'Point', side_id: receiverId, point_kind: 'double_fault' })
            }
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
