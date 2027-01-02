import { useEffect } from 'react'
import { useNavigate, useParams } from 'react-router-dom'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { CalendarClock, MapPin, Trophy } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { Button } from '@/components/ui/button'
import { LinkLandingCard } from '@/components/agon/LinkLandingCard'
import { SportBadge } from '@/components/agon/SportBadge'
import { clearPendingInvite } from '@/lib/pendingInvite'
import { relativeTime, scheduledDateTime } from '@/lib/datetime'
import { tournamentFormatLabel } from '@/lib/tournaments'

type TournamentJoinLinkPreview = components['schemas']['TournamentJoinLinkPreview']
type Tournament = components['schemas']['Tournament']

/**
 * The tournament join-link landing screen (`/join-tournament/:token`), the
 * tournament counterpart of `JoinMatchPage`. Reached once the visitor is
 * signed in; previews the link via the public by-token endpoint and joins
 * with `POST /tournaments/:id/join`. A visitor already in the tournament goes
 * straight to it.
 */
export function JoinTournamentPage() {
  const { token } = useParams<{ token: string }>()
  const navigate = useNavigate()
  const queryClient = useQueryClient()

  useEffect(() => {
    clearPendingInvite()
  }, [])

  const preview = useQuery({
    queryKey: ['tournament-join-link-by-token', token],
    enabled: !!token,
    retry: false,
    queryFn: async (): Promise<TournamentJoinLinkPreview> => {
      const { data, error } = await fetchClient.GET('/tournament-join-links/by-token/{token}', {
        params: { path: { token: token! } },
      })
      if (error || !data) throw new Error('join-link-not-found')
      return data
    },
  })
  const tournamentId = preview.data?.tournament_id

  const tournamentQuery = useQuery({
    queryKey: ['tournament', tournamentId],
    enabled: !!tournamentId,
    queryFn: async (): Promise<Tournament> => {
      const { data, error } = await fetchClient.GET('/tournaments/{tournament_id}', {
        params: { path: { tournament_id: tournamentId! } },
      })
      if (error || !data) throw new Error('Failed to load this tournament')
      return data
    },
  })
  const alreadyIn = tournamentQuery.data?.viewer_entry_status === 'accepted'

  useEffect(() => {
    if (alreadyIn && tournamentId) navigate(`/tournaments/${tournamentId}`, { replace: true })
  }, [alreadyIn, tournamentId, navigate])

  const join = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.POST('/tournaments/{tournament_id}/join', {
        params: { path: { tournament_id: tournamentId! } },
        body: { token: token! },
      })
      if (error) throw new Error(typeof error === 'string' ? error : 'Could not join this tournament')
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['tournament', tournamentId] })
      navigate(`/tournaments/${tournamentId}`, { replace: true })
    },
  })

  if (preview.isLoading || alreadyIn) {
    return <LinkLandingCard description="Loading this tournament…" />
  }

  const data = preview.data
  if (preview.isError || !data) {
    return (
      <LinkLandingCard
        heading="Link not found"
        description="This join link is invalid, has been revoked, or the tournament is gone."
      >
        <Button
          variant="outline"
          shape="pill"
          size="lg"
          className="w-full"
          onClick={() => navigate('/feed', { replace: true })}
        >
          Go to your feed
        </Button>
      </LinkLandingCard>
    )
  }

  const started = data.status !== 'open'
  const full = data.max_teams != null && data.entry_count >= data.max_teams

  return (
    <LinkLandingCard
      icon={<Trophy className="size-7" />}
      heading="Join this tournament"
      description={
        <>
          <strong className="font-medium text-foreground">{data.tournament_name}</strong> ·{' '}
          {data.max_teams != null
            ? `${data.entry_count}/${data.max_teams} players`
            : `${data.entry_count} ${data.entry_count === 1 ? 'player' : 'players'}`}
        </>
      }
    >
      <div className="mb-4 w-full space-y-2 text-left text-sm">
        <div className="flex flex-wrap items-center gap-2">
          <SportBadge sport={data.match_type} />
          <span className="text-muted-foreground">{tournamentFormatLabel(data.format)}</span>
          <span className="text-muted-foreground" title={relativeTime(data.first_round_starts_at)}>
            <CalendarClock className="mr-1 inline size-3.5 align-text-bottom" />
            {scheduledDateTime(data.first_round_starts_at)}
          </span>
        </div>
        {data.location && (
          <a
            href={`https://www.google.com/maps?q=${data.location.latitude},${data.location.longitude}`}
            target="_blank"
            rel="noreferrer"
            className="flex items-center gap-1.5 text-muted-foreground hover:text-foreground"
          >
            <MapPin className="size-3.5 shrink-0" />
            View location
          </a>
        )}
      </div>

      {started && (
        <p className="mb-3 text-sm text-muted-foreground">
          This tournament has started, so it isn't taking new players. Ask an admin to add you.
        </p>
      )}
      {!started && full && <p className="mb-3 text-sm text-destructive">This tournament is full.</p>}
      {join.isError && <p className="mb-3 text-sm text-destructive">{join.error.message}</p>}

      <Button
        className="w-full"
        shape="pill"
        size="lg"
        disabled={join.isPending || started || full}
        onClick={() => join.mutate()}
      >
        {join.isPending ? 'Joining…' : 'Join'}
      </Button>
      <Button
        variant="ghost"
        className="mt-2 w-full"
        onClick={() => navigate(`/tournaments/${data.tournament_id}`)}
      >
        View tournament
      </Button>
    </LinkLandingCard>
  )
}
