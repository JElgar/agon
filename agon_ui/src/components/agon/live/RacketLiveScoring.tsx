import { useNavigate } from 'react-router-dom'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { Button } from '@/components/ui/button'
import { cn } from '@/lib/utils'
import { useLiveSeq, useUndoTargetSeq } from '@/hooks/useLiveScore'
import { matchScoreQueryKey } from '@/hooks/useMatchScore'
import { LiveIndicator } from '@/components/agon/live/LiveIndicator'
import { UndoLastEventButton } from '@/components/agon/live/UndoLastEventButton'
import { sideDisplayName } from '@/lib/members'

type Match = components['schemas']['Match']
type Score = components['schemas']['Score']
type UpdateMatchInput = components['schemas']['UpdateMatchInput']

/** PATCHes `status: completed` with this device's own view of the live-derived
 *  score, same pattern (and 409-on-disagreement handling) as the other sports. */
function useFinishMatch(match: Match) {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: async () => {
      const score = queryClient.getQueryData<Score | null>(matchScoreQueryKey(match.id))
      const body: UpdateMatchInput = { status: 'completed', score: score ?? undefined }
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

/** One side's row on the scoreboard. */
export interface RacketScoreRow {
  /** A column per set or game. Every side has the same number. */
  sets: number[]
  /** The boxed figure: the current game's points, or the final tally. */
  points: string
  /** Shows the serving dot. */
  serving?: boolean
}

/** The two sides of a racket sport match, named as they read on the page. */
export function racketSides(match: Match): { id: string | undefined; name: string }[] {
  return [0, 1].map((i) => ({
    id: match.sides[i]?.id,
    name: sideDisplayName(match.sides[i]) ?? `Side ${'AB'[i]}`,
  }))
}

/**
 * The live scoring screen every racket sport shares: a scoreboard and one big
 * button per side to award the next point. The server's fold derives
 * everything else from the points, so each sport's page only says how its
 * score reads as two rows. `children` sits under the point buttons, for
 * anything else a sport records.
 */
export function RacketLiveScoring({
  match,
  subtitle,
  rows,
  winnerSideId,
  started,
  openEnded,
  note,
  append,
  canScore = true,
  onPoint,
  beforePoints,
  children,
}: {
  match: Match
  subtitle: string
  rows: [RacketScoreRow, RacketScoreRow]
  winnerSideId?: string
  started: boolean
  /** Nothing ends the match but the scorer finishing it. */
  openEnded?: boolean
  note?: string
  append: { isPending: boolean; error: Error | null }
  /** Whether the next point can be awarded yet. */
  canScore?: boolean
  onPoint: (sideId: string) => void
  /** Sits above the point buttons, for anything to settle before a point. */
  beforePoints?: React.ReactNode
  children?: React.ReactNode
}) {
  const navigate = useNavigate()
  useLiveSeq(match.id)
  const undoSeq = useUndoTargetSeq(match.id)
  const finishMatch = useFinishMatch(match)
  const sides = racketSides(match)
  const winner = winnerSideId ? sides.find((s) => s.id === winnerSideId) : undefined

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
          {sides[0].name} vs {sides[1].name}
        </h1>
        <p className="text-sm text-muted-foreground">{subtitle}</p>
      </div>

      <div className="overflow-hidden rounded-xl border bg-card">
        {rows.map((row, index) => {
          const won = !!winner && winner.id === sides[index].id
          return (
            <div
              key={index}
              className={cn('flex items-center gap-3 px-4 py-3', index === 0 && 'border-b', won && 'bg-primary/5')}
            >
              <span
                className={cn(
                  'flex min-w-0 flex-1 items-center gap-2 text-sm',
                  won ? 'font-semibold' : 'font-medium',
                )}
              >
                <span className="truncate">{sides[index].name}</span>
                {row.serving && (
                  <span
                    role="img"
                    aria-label="Serving"
                    className="size-2 shrink-0 rounded-[3px] border border-lime-700 bg-lime-500"
                  />
                )}
              </span>
              <div className="flex items-center gap-2 tabular-nums">
                {row.sets.map((value, i) => (
                  <span key={i} className="w-7 text-center text-lg font-semibold">
                    {value}
                  </span>
                ))}
              </div>
              <span
                className="w-12 rounded-md bg-muted px-2 py-1 text-center text-lg font-semibold tabular-nums"
                aria-label={`${sides[index].name} ${winner ? 'total' : 'game score'}`}
              >
                {row.points}
              </span>
            </div>
          )
        })}
      </div>

      {note && !winner && <p className="text-center text-xs text-muted-foreground">{note}</p>}

      {winner ? (
        <>
          <p className="text-center text-sm font-medium">{winner.name} wins</p>
          <Button size="lg" disabled={finishMatch.isPending} onClick={() => finishMatch.mutate()}>
            {finishMatch.isPending ? 'Finishing…' : 'Finish match'}
          </Button>
        </>
      ) : (
        <>
          {beforePoints}
          <div className="grid grid-cols-2 gap-3">
            {sides.map(({ id, name }, index) => (
              <Button
                key={index}
                size="lg"
                className="h-24 whitespace-normal text-base"
                disabled={append.isPending || !canScore || !id}
                onClick={() => id && onPoint(id)}
              >
                Point to {name}
              </Button>
            ))}
          </div>
          {children}
          {started && (
            <Button
              variant={openEnded ? 'outline' : 'ghost'}
              size={openEnded ? 'lg' : 'sm'}
              disabled={finishMatch.isPending}
              onClick={() => finishMatch.mutate()}
            >
              {finishMatch.isPending ? 'Finishing…' : openEnded ? 'Finish match' : 'Finish match early'}
            </Button>
          )}
        </>
      )}

      {append.error && <p className="text-center text-xs text-destructive">{append.error.message}</p>}
      {finishMatch.error && <p className="text-center text-xs text-destructive">{finishMatch.error.message}</p>}
    </div>
  )
}
