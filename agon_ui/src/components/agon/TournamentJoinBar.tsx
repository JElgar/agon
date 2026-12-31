import { useMutation, useQueryClient } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { PinnedActionBar } from '@/components/agon/PinnedActionBar'
import { primaryActionClass } from '@/components/agon/football/FootballMatchView'
import { cn } from '@/lib/utils'

type Tournament = components['schemas']['Tournament']

const secondaryActionClass =
  'flex h-[52px] items-center justify-center rounded-2xl border px-5 text-base font-semibold transition-colors hover:bg-accent disabled:opacity-50'

/**
 * The tournament page's pinned bottom bar for a players tournament that's
 * still open: Join (or Request to join) when the viewer can enter by
 * themselves, and Leave (or Cancel request) once they have. Renders nothing
 * once it starts, or for a private tournament the viewer isn't in: a private
 * one is joined through a link, or an admin adds you.
 */
export function hasTournamentJoinBar(tournament: Tournament): boolean {
  if (tournament.entry_audience !== 'players' || tournament.status !== 'open') return false
  return !!tournament.viewer_entry_status || !!tournament.open_join
}

export function TournamentJoinBar({ tournament }: { tournament: Tournament }) {
  const queryClient = useQueryClient()
  const invalidate = () => queryClient.invalidateQueries({ queryKey: ['tournament', tournament.id] })
  const path = { params: { path: { tournament_id: tournament.id } } }

  const join = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.POST('/tournaments/{tournament_id}/join', {
        ...path,
        body: {},
      })
      if (error) throw new Error(typeof error === 'string' ? error : 'Could not join this tournament')
    },
    onSuccess: invalidate,
  })
  const leave = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.POST('/tournaments/{tournament_id}/leave', path)
      if (error) throw new Error(typeof error === 'string' ? error : 'Could not leave this tournament')
    },
    onSuccess: invalidate,
  })

  if (!hasTournamentJoinBar(tournament)) return null
  const status = tournament.viewer_entry_status

  const full = tournament.max_teams != null && tournament.entry_count >= tournament.max_teams
  const error = (join.error ?? leave.error)?.message
  const busy = join.isPending || leave.isPending

  return (
    <PinnedActionBar className="flex flex-col gap-1.5 md:rounded-2xl md:border">
      {error && <p className="text-center text-xs text-destructive">{error}</p>}
      {status === 'accepted' && (
        <div className="flex items-center gap-3">
          <p className="flex-1 text-sm font-semibold">You're in this tournament</p>
          <button type="button" className={secondaryActionClass} disabled={busy} onClick={() => leave.mutate()}>
            {leave.isPending ? 'Leaving…' : 'Leave'}
          </button>
        </div>
      )}
      {status === 'requested' && (
        <div className="flex items-center gap-3">
          <div className="flex-1">
            <p className="text-sm font-semibold">Request sent</p>
            <p className="text-xs text-muted-foreground">An admin will approve it</p>
          </div>
          <button type="button" className={secondaryActionClass} disabled={busy} onClick={() => leave.mutate()}>
            Cancel request
          </button>
        </div>
      )}
      {!status && (
        <button
          type="button"
          className={cn(primaryActionClass, 'w-full flex-none', (full || busy) && 'pointer-events-none opacity-60')}
          disabled={full || busy}
          onClick={() => join.mutate()}
        >
          {full ? 'Tournament full' : tournament.open_join?.requires_approval ? 'Request to join' : 'Join tournament'}
        </button>
      )}
    </PinnedActionBar>
  )
}
