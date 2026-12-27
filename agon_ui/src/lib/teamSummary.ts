import { useQuery } from '@tanstack/react-query'
import { format, isThisYear } from 'date-fns'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import type { MatchType } from '@/lib/sports'

type TeamSummary = components['schemas']['TeamSummary']
type TeamRecord = components['schemas']['TeamRecord']
export type TeamOutcome = components['schemas']['TeamOutcome']
export type TeamMatchKind = components['schemas']['TeamMatchKind']

/**
 * A team's stats summary (`GET /teams/{id}/summary`) for one sport, or for
 * its most-played sport when `sport` is omitted; `range` limits the records
 * (not form or next match) to matches in that window. Everything on the Teams tab
 * and the team page that isn't the roster comes from here: the sports it
 * plays, its record, form, streak and next match.
 *
 * The query keys are shared by both pages, so a team opened from the Teams
 * tab is already cached. A failure (including 503 when the stats store isn't
 * configured) isn't retried: callers just leave the stats out.
 */
export function useTeamSummary(
  teamId: string | undefined,
  sport?: MatchType,
  range?: { from?: string; to?: string },
) {
  const from = range?.from
  const to = range?.to
  return useQuery({
    queryKey:
      from || to
        ? ['team-summary', teamId, sport ?? null, from ?? null, to ?? null]
        : sport
          ? ['team-summary', teamId, sport]
          : ['team-summary', teamId],
    enabled: !!teamId,
    retry: false,
    staleTime: 60_000,
    queryFn: async (): Promise<TeamSummary> => {
      const { data, error } = await fetchClient.GET('/teams/{team_id}/summary', {
        params: {
          path: { team_id: teamId! },
          query: {
            ...(sport ? { sport } : {}),
            ...(from ? { from } : {}),
            ...(to ? { to } : {}),
          },
        },
      })
      if (error || !data) throw new Error('Failed to load team stats')
      return data
    },
  })
}

export const OUTCOME_LETTER: Record<TeamOutcome, string> = { won: 'W', drawn: 'D', lost: 'L' }

/** Solid result-badge colours (theme tokens, so dark mode follows). */
export const OUTCOME_BADGE: Record<TeamOutcome, string> = {
  won: 'bg-success text-success-foreground',
  drawn: 'bg-muted-foreground text-background',
  lost: 'bg-destructive text-destructive-foreground',
}

export const KIND_LABEL: Record<TeamMatchKind, string> = {
  league: 'League',
  cup: 'Cup',
  friendly: 'Friendly',
  squad: 'Squad game',
  pickup: 'Pickup',
}

/** "Sat 15 Nov" (adds the year outside this one), plus " · 10:30" with `time`. */
export function formatMatchDay(iso: string, time = false): string {
  const d = new Date(iso)
  const day = format(d, isThisYear(d) ? 'EEE d MMM' : 'EEE d MMM yyyy')
  return time ? `${day} · ${format(d, 'HH:mm')}` : day
}

/** `won / played` as a whole percentage, or `null` before the first match. */
export function winRate(record: Pick<TeamRecord, 'played' | 'won'>): number | null {
  return record.played === 0 ? null : Math.round((record.won / record.played) * 100)
}

/**
 * The scoreline figures a record card shows under W–D–L, in the sport's own
 * terms. Empty for a sport without its own scoreline (tennis, squash, …).
 */
export function recordFigures(
  sport: MatchType,
  record: TeamRecord,
): { value: string; label: string }[] {
  const perMatch = (n: number) =>
    record.played === 0 ? '' : ` · ${(n / record.played).toFixed(2)}/match`
  const signed = (n: number) => (n > 0 ? `+${n}` : `${n}`)
  const football = record.result.football
  if (sport === 'football' && football) {
    const out = [
      { value: `${football.goals_for}`, label: `Goals for${perMatch(football.goals_for)}` },
      {
        value: `${football.goals_against}`,
        label: `Against${perMatch(football.goals_against)}`,
      },
      { value: signed(football.goals_for - football.goals_against), label: 'Goal difference' },
    ]
    const cleanSheets = record.stats.football?.clean_sheets
    if (cleanSheets !== undefined) out.push({ value: `${cleanSheets}`, label: 'Clean sheets' })
    return out
  }
  const netball = record.result.netball
  if (sport === 'netball' && netball) {
    return [
      { value: `${netball.goals_for}`, label: `Goals for${perMatch(netball.goals_for)}` },
      {
        value: `${netball.goals_against}`,
        label: `Against${perMatch(netball.goals_against)}`,
      },
      { value: signed(netball.goals_for - netball.goals_against), label: 'Goal difference' },
    ]
  }
  const cricket = record.result.cricket
  if (sport === 'cricket' && cricket) {
    return [
      { value: `${cricket.runs_for}`, label: `Runs scored${perMatch(cricket.runs_for)}` },
      { value: `${cricket.runs_against}`, label: `Runs conceded${perMatch(cricket.runs_against)}` },
      { value: `${cricket.wickets_taken}`, label: 'Wickets taken' },
      { value: `${cricket.wickets_lost}`, label: 'Wickets lost' },
    ]
  }
  return []
}
