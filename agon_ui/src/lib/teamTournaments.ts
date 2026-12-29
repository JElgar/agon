import { useQuery } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'

type MatchTournamentInfo = components['schemas']['MatchTournamentInfo']
type TournamentStandings = components['schemas']['TournamentStandings']
type TournamentStandingsRow = components['schemas']['TournamentStandingsRow']

/** Tournament statuses, in the order the boxes are listed. */
const STATUS_ORDER: Record<string, number> = { in_progress: 0, open: 1, completed: 2 }
export const TOURNAMENT_STATUS_LABEL: Record<string, string> = {
  in_progress: 'In progress',
  open: 'Not started',
  completed: 'Finished',
}

/**
 * The leagues and cups a team has played in, from its league and cup
 * matches (`GET /matches?team_id=…&kind=league|cup`, each carrying its
 * `MatchTournamentInfo`), live ones first. A tournament shows once its
 * first fixture exists.
 */
export function useTeamTournaments(teamId: string | undefined) {
  return useQuery({
    queryKey: ['team-tournaments', teamId],
    enabled: !!teamId,
    retry: false,
    staleTime: 60_000,
    queryFn: async (): Promise<MatchTournamentInfo[]> => {
      const kinds = ['league', 'cup'] as const
      const pages = await Promise.all(
        kinds.map(async (kind) => {
          const { data, error } = await fetchClient.GET('/matches', {
            params: { query: { team_id: [teamId!], kind, limit: 50 } },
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
}

/** `GET /tournaments/{id}/standings`, ordered by points. */
export function standingsQuery(tournamentId: string) {
  return {
    queryKey: ['tournament-standings', tournamentId],
    retry: false,
    queryFn: async (): Promise<TournamentStandings> => {
      const { data, error } = await fetchClient.GET('/tournaments/{tournament_id}/standings', {
        params: { path: { tournament_id: tournamentId } },
      })
      if (error || !data) throw new Error('Failed to load standings')
      return data
    },
  }
}

/** A team's 1-based position and row in `rows`, or `null` before its first result. */
export function standingOf(rows: TournamentStandingsRow[], teamId: string) {
  const at = rows.findIndex((r) => r.entrant_id === teamId)
  return at < 0 ? null : { position: at + 1, row: rows[at], leader: rows[0] }
}

export function ordinalSuffix(n: number): string {
  const tens = n % 100
  if (tens >= 11 && tens <= 13) return 'th'
  return ['th', 'st', 'nd', 'rd'][n % 10] ?? 'th'
}
