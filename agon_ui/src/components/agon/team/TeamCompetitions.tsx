import type { ReactNode } from 'react'
import { useQueries, useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { ChevronRight, Handshake, Trophy, Users } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { cn } from '@/lib/utils'

type TeamSummary = components['schemas']['TeamSummary']
type MatchTournamentInfo = components['schemas']['MatchTournamentInfo']
type TournamentStandings = components['schemas']['TournamentStandings']

/** Tournament statuses, in the order the boxes are listed. */
const STATUS_ORDER: Record<string, number> = { in_progress: 0, open: 1, completed: 2 }
const STATUS_LABEL: Record<string, string> = {
  in_progress: 'In progress',
  open: 'Not started',
  completed: 'Finished',
}

/**
 * The team's competitions, as boxes: each league or cup it has played in,
 * then Friendlies and Squad games when it has any.
 *
 * Built from existing endpoints, with no team-specific competitions API:
 * - the tournaments come from the team's league and cup matches (`GET
 *   /matches?team_id=…&kind=league|cup`, each carrying its
 *   `MatchTournamentInfo`), so a tournament shows once its first fixture
 *   exists;
 * - a league's position and points come from its standings (`GET
 *   /tournaments/{id}/standings`, ordered by points);
 * - Friendlies and Squad games are the summary's `friendly` / `squad`
 *   records for the selected sport.
 */
export function TeamCompetitions({
  teamId,
  summary,
}: {
  teamId: string
  summary: TeamSummary | undefined
}) {
  const tournamentsQuery = useQuery({
    queryKey: ['team-tournaments', teamId],
    retry: false,
    staleTime: 60_000,
    queryFn: async (): Promise<MatchTournamentInfo[]> => {
      const kinds = ['league', 'cup'] as const
      const pages = await Promise.all(
        kinds.map(async (kind) => {
          const { data, error } = await fetchClient.GET('/matches', {
            params: { query: { team_id: [teamId], kind, limit: 50 } },
          })
          if (error || !data) throw new Error('Failed to load tournament matches')
          return data.items
        }),
      )
      const byId = new Map<string, MatchTournamentInfo>()
      for (const m of pages.flat()) {
        if (m.tournament && !byId.has(m.tournament.tournament_id)) {
          byId.set(m.tournament.tournament_id, m.tournament)
        }
      }
      return [...byId.values()]
        .filter((t) => t.status !== 'cancelled')
        .sort((a, b) => (STATUS_ORDER[a.status] ?? 3) - (STATUS_ORDER[b.status] ?? 3))
    },
  })
  const tournaments = tournamentsQuery.data ?? []
  const leagues = tournaments.filter((t) => t.format === 'league')

  const standings = useQueries({
    queries: leagues.map((t) => ({
      queryKey: ['tournament-standings', t.tournament_id],
      retry: false,
      queryFn: async (): Promise<TournamentStandings> => {
        const { data, error } = await fetchClient.GET('/tournaments/{tournament_id}/standings', {
          params: { path: { tournament_id: t.tournament_id } },
        })
        if (error || !data) throw new Error('Failed to load standings')
        return data
      },
    })),
  })
  const standingOf = new Map(
    leagues.map((t, i) => {
      const rows = standings[i]?.data?.rows ?? []
      const at = rows.findIndex((r) => r.entrant_id === teamId)
      return [t.tournament_id, at < 0 ? null : { position: at + 1, row: rows[at] }]
    }),
  )

  const friendly = summary?.friendly
  const squad = summary?.squad
  const hasFriendlies = !!friendly && friendly.played > 0
  const hasSquad = !!squad && squad.games > 0
  if (tournaments.length === 0 && !hasFriendlies && !hasSquad) return null

  return (
    <section className="flex flex-col gap-2.5">
      <h2 className="px-1 font-display text-lg font-bold">Competitions</h2>

      {tournaments.map((t) => {
        const standing = standingOf.get(t.tournament_id)
        const status = STATUS_LABEL[t.status] ?? t.status
        const sub =
          t.format === 'league' && standing
            ? `${status} · ${standing.row.points} pts from ${standing.row.played}`
            : `${t.format === 'league' ? 'League' : 'Cup'} · ${status}`
        return (
          <CompetitionBox
            key={t.tournament_id}
            to={`/tournaments/${t.tournament_id}`}
            badge={
              t.format === 'league' && standing ? (
                <span className="font-display text-lg font-extrabold">
                  {standing.position}
                  <span className="text-[11px]">{ordinalSuffix(standing.position)}</span>
                </span>
              ) : (
                <Trophy className="size-[22px]" />
              )
            }
            badgeClass={
              t.format === 'league' && standing
                ? 'bg-foreground text-warning'
                : 'bg-warning/25 text-foreground'
            }
            title={t.tournament_name}
            sub={sub}
          />
        )
      })}

      {hasFriendlies && (
        <CompetitionBox
          badge={<Handshake className="size-[22px]" />}
          title="Friendlies"
          sub={`${friendly.played} played · ${friendly.won}–${friendly.drawn}–${friendly.lost}`}
        />
      )}
      {hasSquad && (
        <CompetitionBox
          badge={<Users className="size-[22px]" />}
          title="Squad games"
          sub={`${squad.games} played`}
        />
      )}
    </section>
  )
}

function CompetitionBox({
  to,
  badge,
  badgeClass = 'bg-muted text-muted-foreground',
  title,
  sub,
}: {
  to?: string
  badge: ReactNode
  badgeClass?: string
  title: string
  sub: string
}) {
  const body = (
    <>
      <span
        className={cn('flex size-11 shrink-0 items-center justify-center rounded-[14px]', badgeClass)}
      >
        {badge}
      </span>
      <span className="min-w-0 flex-1">
        <span className="block truncate text-[15px] font-bold">{title}</span>
        <span className="block truncate text-xs text-muted-foreground">{sub}</span>
      </span>
    </>
  )
  const className = 'flex items-center gap-3 rounded-[20px] border bg-card px-4 py-3.5'
  if (!to) return <div className={className}>{body}</div>
  return (
    <Link to={to} className={cn(className, 'transition-colors hover:bg-accent/40')}>
      {body}
      <ChevronRight className="size-[18px] shrink-0 text-muted-foreground" />
    </Link>
  )
}

function ordinalSuffix(n: number): string {
  const tens = n % 100
  if (tens >= 11 && tens <= 13) return 'th'
  return ['th', 'st', 'nd', 'rd'][n % 10] ?? 'th'
}
