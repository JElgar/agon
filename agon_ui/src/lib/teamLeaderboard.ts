import { useQuery } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import type { MatchType } from '@/lib/sports'

type TeamLeaderboard = components['schemas']['TeamLeaderboard']
type TeamLeaderboardRow = components['schemas']['TeamLeaderboardRow']
export type TeamLeaderboardScope = components['schemas']['TeamLeaderboardScope']

export interface LeaderboardQuery {
  sport: MatchType | undefined
  /** Which of the team's matches count (default: all, squad games included). */
  scope?: TeamLeaderboardScope
  /** Only this tournament's matches (a league season). */
  tournamentId?: string
  from?: string
  to?: string
}

/** `GET /teams/{id}/leaderboard`. Not retried; callers leave the board out on failure. */
export function useTeamLeaderboard(teamId: string | undefined, q: LeaderboardQuery) {
  return useQuery({
    queryKey: ['team-leaderboard', teamId, q.sport, q.scope ?? 'all', q.tournamentId, q.from, q.to],
    enabled: !!teamId && !!q.sport,
    retry: false,
    staleTime: 60_000,
    queryFn: async (): Promise<TeamLeaderboard> => {
      const { data, error } = await fetchClient.GET('/teams/{team_id}/leaderboard', {
        params: {
          path: { team_id: teamId! },
          query: {
            sport: q.sport!,
            ...(q.scope ? { scope: q.scope } : {}),
            ...(q.tournamentId ? { tournament_id: q.tournamentId } : {}),
            ...(q.from ? { from: q.from } : {}),
            ...(q.to ? { to: q.to } : {}),
          },
        },
      })
      if (error || !data) throw new Error('Failed to load leaderboard')
      return data
    },
  })
}

/** One contribution column: its short header and how to read it off a row. */
export interface StatColumn {
  header: string
  label: string
  value: (row: TeamLeaderboardRow) => number
}

/**
 * The "Contributions" columns for a sport, in its own terms: goals and
 * assists for football, goals for netball, runs and wickets for cricket.
 * A sport without its own counters falls back to wins.
 */
export function contributionColumns(sport: MatchType): StatColumn[] {
  switch (sport) {
    case 'football':
      return [
        { header: 'G', label: 'goals', value: (r) => r.stats.football?.goals ?? 0 },
        { header: 'A', label: 'assists', value: (r) => r.stats.football?.assists ?? 0 },
      ]
    case 'netball':
      return [{ header: 'G', label: 'goals', value: (r) => r.stats.netball?.goals ?? 0 }]
    case 'cricket':
      return [
        { header: 'R', label: 'runs', value: (r) => r.stats.cricket?.runs ?? 0 },
        { header: 'W', label: 'wickets', value: (r) => r.stats.cricket?.wickets ?? 0 },
      ]
    default:
      return [{ header: 'W', label: 'wins', value: (r) => r.won }]
  }
}

/** Rows ranked by contributions: the columns summed, then the first column. */
export function rankByContributions(rows: TeamLeaderboardRow[], sport: MatchType) {
  const cols = contributionColumns(sport)
  const total = (r: TeamLeaderboardRow) => cols.reduce((n, c) => n + c.value(r), 0)
  return rows
    .slice()
    .sort((a, b) => total(b) - total(a) || cols[0].value(b) - cols[0].value(a) || b.played - a.played)
}

/** The fewest appearances for a win rate to count. */
export const WIN_RATE_MIN_APPS = 5

/** Rows ranked by win rate, among players with 5+ appearances. */
export function rankByWinRate(rows: TeamLeaderboardRow[]) {
  const pct = (r: TeamLeaderboardRow) => (r.played === 0 ? 0 : r.won / r.played)
  return rows
    .filter((r) => r.played >= WIN_RATE_MIN_APPS)
    .sort((a, b) => pct(b) - pct(a) || b.played - a.played)
}

/** A row's win rate as a whole percentage. */
export function rowWinPct(row: TeamLeaderboardRow): number {
  return row.played === 0 ? 0 : Math.round((row.won / row.played) * 100)
}
