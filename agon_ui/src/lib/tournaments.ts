import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'

export type Tournament = components['schemas']['Tournament']
export type TournamentEntry = components['schemas']['TournamentEntry']
export type TournamentMatchSummary = components['schemas']['TournamentMatchSummary']

/** How long a finished tournament's data stays in memory. */
export const FINISHED_GC_MS = 24 * 60 * 60 * 1000

/** A `staleTime` for a tournament's or match's data: a finished one isn't
 *  fetched again for a while. Results can still be corrected, so it's short. */
export function resultStaleTime(status: string | undefined): number {
  return status === 'completed' || status === 'cancelled' ? 10 * 60 * 1000 : 0
}

export function tournamentFormatLabel(format: Tournament['format']): string {
  if (format === 'knockout') return 'Knockout'
  if (format === 'rotating') return 'Rotating teams'
  return 'League'
}

export function tournamentStatusLabel(status: string): string {
  switch (status) {
    case 'open':
      return 'Scheduled'
    case 'in_progress':
      return 'In progress'
    case 'completed':
      return 'Completed'
    case 'cancelled':
      return 'Cancelled'
    default:
      return status
  }
}

/** One line on who can join a tournament without an admin adding them. */
export function tournamentJoinSummary(tournament: Tournament): string {
  const policy = tournament.open_join
  if (!policy) return 'Private: players join with a link, or an admin adds them'
  const min =
    policy.min_matches_played != null ? ` · at least ${policy.min_matches_played} matches played` : ''
  return policy.requires_approval
    ? `Anyone can ask to join, and an admin approves${min}`
    : `Anyone can join${min}`
}

export function tournamentEntryAudienceLabel(audience: Tournament['entry_audience']): string {
  return audience === 'teams' ? 'Teams' : 'Players'
}

/** Every entry in a tournament, oldest first — walks
 *  `GET /tournaments/{id}/entries` to the end. */
export async function listAllTournamentEntries(tournamentId: string): Promise<TournamentEntry[]> {
  const items: TournamentEntry[] = []
  let cursor: string | undefined
  do {
    const { data, error } = await fetchClient.GET('/tournaments/{tournament_id}/entries', {
      params: { path: { tournament_id: tournamentId }, query: { cursor, limit: 50 } },
    })
    if (error || !data) throw new Error('Failed to load entries')
    items.push(...data.items)
    cursor = data.next_cursor
  } while (cursor)
  return items.sort(
    (a, b) =>
      a.created_at.localeCompare(b.created_at) || a.entrant_id.localeCompare(b.entrant_id),
  )
}

/** Every match generated for a tournament, oldest first — walks
 *  `GET /tournaments/{id}/matches` to the end. */
export async function listAllTournamentMatches(
  tournamentId: string,
): Promise<TournamentMatchSummary[]> {
  const items: TournamentMatchSummary[] = []
  let cursor: string | undefined
  do {
    const { data, error } = await fetchClient.GET('/tournaments/{tournament_id}/matches', {
      params: { path: { tournament_id: tournamentId }, query: { cursor, limit: 50 } },
    })
    if (error || !data) throw new Error("Failed to load this tournament's matches")
    items.push(...data.items)
    cursor = data.next_cursor
  } while (cursor)
  return items.sort(compareTournamentMatches)
}

/** Round, then start time, then bracket slot, then id, so equal times keep
 *  the same order on every load. */
export function compareTournamentMatches(
  a: TournamentMatchSummary,
  b: TournamentMatchSummary,
): number {
  return (
    a.round - b.round ||
    new Date(a.starts_at).getTime() - new Date(b.starts_at).getTime() ||
    a.slot - b.slot ||
    a.id.localeCompare(b.id)
  )
}

/** Group a tournament's matches by round, in round order — the shared shape
 *  for both a knockout bracket's columns and a league's matchday sections. */
export function groupMatchesByRound(
  matches: TournamentMatchSummary[],
): [number, TournamentMatchSummary[]][] {
  const byRound = new Map<number, TournamentMatchSummary[]>()
  for (const m of [...matches].sort(compareTournamentMatches)) {
    const list = byRound.get(m.round) ?? []
    list.push(m)
    byRound.set(m.round, list)
  }
  return Array.from(byRound.entries()).sort(([a], [b]) => a - b)
}

/** "Final", "Semi-final", "Quarter-final" or "Round N" for a knockout round. */
export function roundLabel(round: number, totalRounds: number): string {
  const roundsFromEnd = totalRounds - round;
  if (roundsFromEnd === 1) return "Final";
  if (roundsFromEnd === 2) return "Semi-final";
  if (roundsFromEnd === 3) return "Quarter-final";
  return `Round ${round + 1}`;
}
