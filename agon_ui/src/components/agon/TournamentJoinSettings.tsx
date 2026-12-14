import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Check, Link2, Pencil, Trash2, X } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { Avatar } from '@/components/agon/Avatar'
import { CopyInviteButton } from '@/components/agon/CopyInviteButton'
import { CARD, FormSection } from '@/components/agon/logmatch/parts'
import { tournamentJoinSummary } from '@/lib/tournaments'

type Tournament = components['schemas']['Tournament']
type TournamentEntry = components['schemas']['TournamentEntry']
type TournamentJoinLink = components['schemas']['TournamentJoinLink']

/** Who may enter without an admin adding them, as the editor offers it. */
type JoinMode = 'private' | 'open' | 'approval'

function joinModeOf(tournament: Tournament): JoinMode {
  if (!tournament.open_join) return 'private'
  return tournament.open_join.requires_approval ? 'approval' : 'open'
}

const MODE_LABELS: Record<JoinMode, { title: string; detail: string }> = {
  private: { title: 'Private', detail: 'Players join with a link, or an admin adds them' },
  open: { title: 'Anyone can join', detail: 'Players join straight away' },
  approval: { title: 'Anyone can ask to join', detail: 'An admin approves each request' },
}

/**
 * "Who can join" for a players tournament: private (link or admin only, the
 * default), open, or open with approval, plus an optional minimum of matches
 * played. The same choice a match's ringer settings make, with one policy for
 * the whole tournament. Read-only for everyone; an admin gets Edit.
 */
export function TournamentWhoCanJoin({ tournament }: { tournament: Tournament }) {
  const queryClient = useQueryClient()
  const canManage = tournament.viewer_role != null
  const [editing, setEditing] = useState(false)
  const [mode, setMode] = useState<JoinMode>(joinModeOf(tournament))
  const [minMatches, setMinMatches] = useState(
    tournament.open_join?.min_matches_played?.toString() ?? '',
  )

  const save = useMutation({
    mutationFn: async () => {
      const path = { params: { path: { tournament_id: tournament.id } } }
      const { error } =
        mode === 'private'
          ? await fetchClient.DELETE('/tournaments/{tournament_id}/open-join', path)
          : await fetchClient.PUT('/tournaments/{tournament_id}/open-join', {
              ...path,
              body: {
                audience: 'individuals',
                requires_approval: mode === 'approval',
                min_matches_played: minMatches.trim() ? Number(minMatches) : undefined,
              },
            })
      if (error) throw new Error(typeof error === 'string' ? error : 'Could not save who can join')
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['tournament', tournament.id] })
      setEditing(false)
    },
  })

  if (!editing) {
    return (
      <div className="flex items-center justify-between rounded-xl border bg-card p-4">
        <div>
          <p className="text-sm font-medium">Who can join</p>
          <p className="text-xs text-muted-foreground">{tournamentJoinSummary(tournament)}</p>
        </div>
        {canManage && tournament.status === 'open' && (
          <Button
            variant="ghost"
            size="sm"
            className="h-7 shrink-0 gap-1 px-2 text-xs text-muted-foreground"
            onClick={() => {
              setMode(joinModeOf(tournament))
              setMinMatches(tournament.open_join?.min_matches_played?.toString() ?? '')
              setEditing(true)
            }}
          >
            <Pencil className="size-3" /> Edit
          </Button>
        )}
      </div>
    )
  }

  return (
    <div className="rounded-xl border bg-card p-4">
      <p className="mb-3 text-sm font-medium">Who can join</p>
      <div className="flex flex-col gap-2" role="radiogroup">
        {(Object.keys(MODE_LABELS) as JoinMode[]).map((m) => (
          <label
            key={m}
            className="flex cursor-pointer items-start gap-2.5 rounded-lg border p-2.5 has-[:checked]:border-primary has-[:checked]:bg-primary/5"
          >
            <input
              type="radio"
              name="tournament-join-mode"
              className="mt-0.5"
              checked={mode === m}
              onChange={() => setMode(m)}
            />
            <span>
              <span className="block text-sm font-semibold">{MODE_LABELS[m].title}</span>
              <span className="block text-xs text-muted-foreground">{MODE_LABELS[m].detail}</span>
            </span>
          </label>
        ))}
      </div>
      {mode !== 'private' && (
        <div className="mt-3 flex items-center gap-2">
          <Label htmlFor="tournament-min-matches" className="flex-1 text-xs">
            Minimum matches played in this sport
          </Label>
          <input
            id="tournament-min-matches"
            type="number"
            min={0}
            placeholder="No minimum"
            value={minMatches}
            onChange={(e) => setMinMatches(e.target.value)}
            className="h-8 w-28 rounded-md border bg-background px-2 text-sm"
          />
        </div>
      )}
      {save.isError && <p className="mt-2 text-xs text-destructive">{save.error.message}</p>}
      <div className="mt-3 flex gap-2">
        <Button size="sm" disabled={save.isPending} onClick={() => save.mutate()}>
          {save.isPending ? 'Saving…' : 'Save'}
        </Button>
        <Button size="sm" variant="outline" disabled={save.isPending} onClick={() => setEditing(false)}>
          Cancel
        </Button>
      </div>
    </div>
  )
}

/**
 * A tournament's shareable join links, for its admins: make a link, copy or
 * share it, revoke it. Anyone with a link can join while the tournament is
 * open, whatever "Who can join" says.
 */
export function TournamentJoinLinks({ tournament }: { tournament: Tournament }) {
  const queryClient = useQueryClient()
  const queryKey = ['tournament', tournament.id, 'join-links']

  const links = useQuery({
    queryKey,
    queryFn: async (): Promise<TournamentJoinLink[]> => {
      const { data, error } = await fetchClient.GET('/tournaments/{tournament_id}/join-links', {
        params: { path: { tournament_id: tournament.id } },
      })
      if (error || !data) throw new Error('Could not load join links')
      return data
    },
  })

  const create = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.POST('/tournaments/{tournament_id}/join-links', {
        params: { path: { tournament_id: tournament.id } },
      })
      if (error) throw new Error(typeof error === 'string' ? error : 'Could not create a join link')
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey }),
  })

  const revoke = useMutation({
    mutationFn: async (linkId: string) => {
      const { error } = await fetchClient.DELETE(
        '/tournaments/{tournament_id}/join-links/{join_link_id}',
        { params: { path: { tournament_id: tournament.id, join_link_id: linkId } } },
      )
      if (error) throw new Error('Could not revoke that link')
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey }),
  })

  const active = (links.data ?? []).filter((l) => !l.revoked_at)

  return (
    <div className="rounded-xl border bg-card p-4">
      <div className="mb-2 flex items-center justify-between">
        <div>
          <p className="text-sm font-medium">Join links</p>
          <p className="text-xs text-muted-foreground">Anyone with a link can join until it starts</p>
        </div>
        <Button
          variant="outline"
          size="sm"
          className="h-8 gap-1"
          disabled={create.isPending}
          onClick={() => create.mutate()}
        >
          <Link2 className="size-3.5" /> New link
        </Button>
      </div>
      {active.length === 0 && !links.isLoading && (
        <p className="text-xs text-muted-foreground">No links yet.</p>
      )}
      {active.map((link, i) => (
        <div key={link.id} className="flex items-center gap-2 border-t py-2 first:border-t-0">
          <span className="flex-1 truncate text-sm">Link {active.length - i}</span>
          <CopyInviteButton token={link.token} kind="join-tournament" />
          <button
            type="button"
            aria-label="Revoke link"
            className="flex size-7 items-center justify-center rounded-full text-muted-foreground hover:text-destructive"
            disabled={revoke.isPending}
            onClick={() => revoke.mutate(link.id)}
          >
            <Trash2 className="size-3.5" />
          </button>
        </div>
      ))}
      {(create.error ?? revoke.error) && (
        <p className="mt-2 text-xs text-destructive">{(create.error ?? revoke.error)?.message}</p>
      )}
    </div>
  )
}

/**
 * Requests to join a tournament that asks players to request first, for its
 * admins to approve or decline. Declining removes the request.
 */
export function TournamentJoinRequests({
  tournament,
  requests,
  displays,
}: {
  tournament: Tournament
  requests: TournamentEntry[]
  displays: Map<string, { name: string; imageUrl?: string }>
}) {
  const queryClient = useQueryClient()
  const invalidate = () => queryClient.invalidateQueries({ queryKey: ['tournament', tournament.id] })

  const approve = useMutation({
    mutationFn: async (entrantId: string) => {
      const { error } = await fetchClient.POST(
        '/tournaments/{tournament_id}/entries/{entrant_id}/approve',
        { params: { path: { tournament_id: tournament.id, entrant_id: entrantId } } },
      )
      if (error) throw new Error(typeof error === 'string' ? error : 'Could not approve that request')
    },
    onSuccess: invalidate,
  })
  const decline = useMutation({
    mutationFn: async (entrantId: string) => {
      const { error } = await fetchClient.DELETE('/tournaments/{tournament_id}/entries/{entrant_id}', {
        params: { path: { tournament_id: tournament.id, entrant_id: entrantId } },
      })
      if (error) throw new Error('Could not decline that request')
    },
    onSuccess: invalidate,
  })

  if (requests.length === 0) return null
  const busy = approve.isPending || decline.isPending

  return (
    <FormSection title={`Requests to join (${requests.length})`}>
      <div className={CARD}>
        {requests.map((entry) => {
          const display = displays.get(entry.entrant_id)
          const name = display?.name ?? 'Player'
          return (
            <div key={entry.entrant_id} className="flex items-center gap-2.5 border-b py-2.5 last:border-b-0">
              <Avatar name={name} imageUrl={display?.imageUrl} size="md" />
              <span className="flex-1 truncate text-sm font-semibold">{name}</span>
              <Button
                size="sm"
                variant="outline"
                className="h-8 gap-1"
                disabled={busy}
                onClick={() => decline.mutate(entry.entrant_id)}
              >
                <X className="size-3.5" /> Decline
              </Button>
              <Button
                size="sm"
                className="h-8 gap-1"
                disabled={busy}
                onClick={() => approve.mutate(entry.entrant_id)}
              >
                <Check className="size-3.5" /> Approve
              </Button>
            </div>
          )
        })}
        {(approve.error ?? decline.error) && (
          <p className="pt-2 text-xs text-destructive">{(approve.error ?? decline.error)?.message}</p>
        )}
      </div>
    </FormSection>
  )
}
