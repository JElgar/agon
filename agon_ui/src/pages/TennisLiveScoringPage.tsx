import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { Button } from '@/components/ui/button'
import { cn } from '@/lib/utils'
import { useAppendTennisEvent, useLiveSeq, useUndoTargetSeq } from '@/hooks/useLiveScore'
import { matchScoreQueryKey, useMatchScore } from '@/hooks/useMatchScore'
import { LiveIndicator } from '@/components/agon/live/LiveIndicator'
import { UndoLastEventButton } from '@/components/agon/live/UndoLastEventButton'
import { tennisFormat } from '@/lib/matchFormat'
import {
  formatSummary,
  gamePointLabel,
  gamesIn,
  setColumns,
  setsWon,
  tennisScoreFrom,
  type TennisScore,
} from '@/lib/tennisScore'
import { sideDisplayName } from '@/lib/members'

type Match = components['schemas']['Match']
type UpdateMatchInput = components['schemas']['UpdateMatchInput']
type Score = components['schemas']['Score']

function sideName(match: Match, index: number, fallback: string): string {
  return sideDisplayName(match.sides[index]) ?? fallback
}

/** PATCHes `status: completed` with this device's own view of the live-derived
 *  score, same pattern (and 409-on-disagreement handling) as the other sports. */
function useFinishTennisMatch(match: Match) {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: async () => {
      const state = tennisScoreFrom(
        queryClient.getQueryData<Score | null>(matchScoreQueryKey(match.id)),
      )
      const body: UpdateMatchInput = { status: 'completed', score: state ?? undefined }
      const { error, response } = await fetchClient.PATCH('/matches/{match_id}', {
        params: { path: { match_id: match.id } },
        body,
      })
      if (response.status === 409) {
        await queryClient.refetchQueries({ queryKey: matchScoreQueryKey(match.id) })
        throw new Error('The live score just changed — check the updated score above, then finish again')
      }
      if (error) throw new Error('Failed to finish the match')
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['match', match.id] })
      queryClient.invalidateQueries({ queryKey: ['feed'] })
      navigate(`/matches/${match.id}`)
    },
  })
}

/**
 * Live scoring for a tennis match at `/matches/:matchId/live` (dispatched from
 * `LiveScoringPage`): one big button per side to award the next point. Games,
 * sets, tiebreaks and the winner are all derived by the server's fold from
 * the point log, so the scoreboard just renders `TennisScore`.
 */
export function TennisLiveScoringPage({ match }: { match: Match }) {
  const navigate = useNavigate()
  const scoreQuery = useMatchScore(match.id, { refetchInterval: 15_000 })
  useLiveSeq(match.id)
  const undoSeq = useUndoTargetSeq(match.id)
  const append = useAppendTennisEvent(match.id)
  const finishMatch = useFinishTennisMatch(match)

  const state: TennisScore | null = tennisScoreFrom(scoreQuery.data)
  const format = tennisFormat(match.format)

  const names = [sideName(match, 0, 'Side A'), sideName(match, 1, 'Side B')]
  const ids = [match.sides[0]?.id, match.sides[1]?.id]
  const columns = setColumns(state)
  const decided = !!state?.winner_side_id
  const started = (state?.points.length ?? 0) > 0
  const winnerId = state?.winner_side_id
  const winnerIndex = winnerId ? ids.indexOf(winnerId) : -1

  const award = (sideId: string | undefined) => {
    if (!sideId || decided) return
    append.mutate({ kind: 'Point', side_id: sideId })
  }

  const serverId = state?.second_serve ? state.server_side_id : undefined
  const serverIndex = serverId ? ids.indexOf(serverId) : -1
  const receiverId = serverIndex >= 0 ? ids[1 - serverIndex] : undefined

  const fault = (sideId: string | undefined) => {
    if (!sideId || decided) return
    append.mutate({ kind: 'Fault', side_id: sideId })
  }

  const doubleFault = () => {
    if (!receiverId || decided) return
    append.mutate({ kind: 'Point', side_id: receiverId, point_kind: 'double_fault' })
  }

  const pointLabel = (index: number) => {
    const mine = (ids[index] && state?.game_points[ids[index]!]) || 0
    const theirs = (ids[1 - index] && state?.game_points[ids[1 - index]!]) || 0
    return gamePointLabel(mine, theirs, { tiebreak: !!state?.tiebreak, noAd: format.no_ad })
  }

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-4">
      <div className="flex items-center justify-between">
        <Button variant="ghost" size="sm" onClick={() => navigate(`/matches/${match.id}`)}>
          Back
        </Button>
        <div className="flex items-center gap-1">
          <UndoLastEventButton matchId={match.id} seq={undoSeq.data} />
          <LiveIndicator />
        </div>
      </div>

      <div>
        <h1 className="text-lg font-semibold">
          {names[0]} vs {names[1]}
        </h1>
        <p className="text-sm text-muted-foreground">
          {formatSummary(format)} · point by point
        </p>
      </div>

      <div className="overflow-hidden rounded-xl border bg-card">
        {[0, 1].map((index) => {
          const winner = decided && state?.winner_side_id === ids[index]
          return (
            <div
              key={index}
              className={cn(
                'flex items-center gap-3 px-4 py-3',
                index === 0 && 'border-b',
                winner && 'bg-primary/5',
              )}
            >
              <span className={cn('min-w-0 flex-1 truncate text-sm', winner ? 'font-semibold' : 'font-medium')}>
                {names[index]}
              </span>
              <div className="flex items-center gap-2 tabular-nums">
                {Array.from({ length: columns }, (_, set) => (
                  <span key={set} className="w-6 text-center text-lg font-semibold">
                    {started ? gamesIn(state, ids[index], set) : 0}
                  </span>
                ))}
              </div>
              <span
                className="w-12 rounded-md bg-muted px-2 py-1 text-center text-lg font-semibold tabular-nums"
                aria-label={`${names[index]} game score`}
              >
                {decided ? setsWon(state, ids[index]) : pointLabel(index)}
              </span>
            </div>
          )
        })}
      </div>

      {state?.tiebreak && !decided && (
        <p className="text-center text-xs text-muted-foreground">Tiebreak</p>
      )}

      {decided ? (
        <>
          <p className="text-center text-sm font-medium">
            {sideName(match, winnerIndex, 'The winner')} wins
          </p>
          <Button size="lg" disabled={finishMatch.isPending} onClick={() => finishMatch.mutate()}>
            {finishMatch.isPending ? 'Finishing…' : 'Finish match'}
          </Button>
        </>
      ) : (
        <>
          <div className="grid grid-cols-2 gap-3">
            {[0, 1].map((index) => (
              <Button
                key={index}
                size="lg"
                className="h-24 whitespace-normal text-base"
                disabled={append.isPending || !ids[index]}
                onClick={() => award(ids[index])}
              >
                Point to {names[index]}
              </Button>
            ))}
          </div>
          {serverIndex >= 0 ? (
            <div className="flex items-center justify-between gap-3 rounded-xl border bg-card px-4 py-3">
              <span className="text-sm font-medium">Second serve · {names[serverIndex]}</span>
              <Button
                variant="outline"
                size="sm"
                disabled={append.isPending || !receiverId}
                onClick={doubleFault}
              >
                Double fault
              </Button>
            </div>
          ) : (
            <div className="grid grid-cols-2 gap-3">
              {[0, 1].map((index) => (
                <Button
                  key={index}
                  variant="outline"
                  disabled={append.isPending || !ids[index]}
                  onClick={() => fault(ids[index])}
                >
                  Fault · {names[index]}
                </Button>
              ))}
            </div>
          )}
          {started && (
            <Button
              variant="ghost"
              size="sm"
              disabled={finishMatch.isPending}
              onClick={() => finishMatch.mutate()}
            >
              {finishMatch.isPending ? 'Finishing…' : 'Finish match early'}
            </Button>
          )}
        </>
      )}

      {append.isError && (
        <p className="text-center text-xs text-destructive">{(append.error as Error).message}</p>
      )}
      {finishMatch.isError && (
        <p className="text-center text-xs text-destructive">{(finishMatch.error as Error).message}</p>
      )}
    </div>
  )
}
