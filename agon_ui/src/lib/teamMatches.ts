import { useQuery } from '@tanstack/react-query'
import { format } from 'date-fns'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import type { MatchType } from '@/lib/sports'
import { matchHeadline } from '@/lib/score'
import type { TeamMatchKind, TeamOutcome } from '@/lib/teamSummary'

type SearchMatch = components['schemas']['SearchMatch']
type MatchSide = components['schemas']['MatchSide']

/** The API's page cap for `GET /matches`. */
const MAX_PAGE = 50

/**
 * One match as a team page shows it: from this team's point of view —
 * what kind of match it is for the team, which side is theirs, and (once
 * confirmed) the result and scoreline.
 */
export interface TeamMatchView {
  match: SearchMatch
  kind: TeamMatchKind
  /** Both sides are this team (an in-house / squad game). */
  inHouse: boolean
  /** "vs Clapton Rovers", or the two side names for an in-house game. */
  title: string
  /** The other side's team id, when it's a team. */
  opponentTeamId?: string
  /** W/D/L for the team; `null` for an in-house game or before a result. */
  outcome: TeamOutcome | null
  /** "3–1" with the team's score first (side A first in-house); `null`
   *  without a confirmed headline score (cricket has none). */
  score: string | null
}

/** Whether `side` is one of `teamId`'s. */
const isOurs = (side: MatchSide, teamId: string) => side.team_id === teamId

/** A side's name as a match row shows it. */
export function sideLabel(side: MatchSide | undefined): string {
  return side?.team_name ?? side?.name ?? 'Opposition'
}

/** Classify `match` for `teamId` — see `TeamMatchView`. */
export function teamMatchView(match: SearchMatch, teamId: string): TeamMatchView {
  const ours = match.sides.filter((s) => isOurs(s, teamId))
  const others = match.sides.filter((s) => !isOurs(s, teamId))
  const inHouse = ours.length > 1 && others.length === 0
  const our = ours[0]
  const opp = others[0]

  let kind: TeamMatchKind
  if (match.tournament) kind = match.tournament.format === 'league' ? 'league' : 'cup'
  else if (inHouse) kind = 'squad'
  else if (opp?.team_id) kind = 'friendly'
  else kind = 'pickup'

  const title = inHouse
    ? `${ours[0].name ?? 'Side A'} vs ${ours[1].name ?? 'Side B'}`
    : `vs ${sideLabel(opp)}`

  let outcome: TeamOutcome | null = null
  let score: string | null = null
  const confirmed = match.confirmed_score
  if (confirmed) {
    const totals = matchHeadline(match, confirmed.score)
    if (inHouse) {
      const [a, b] = ours.map((s) => totals[s.id])
      if (a !== undefined && b !== undefined) score = `${a}–${b}`
    } else if (our) {
      outcome = !confirmed.winner_side_id
        ? 'drawn'
        : confirmed.winner_side_id === our.id
          ? 'won'
          : 'lost'
      const f = totals[our.id]
      const a = opp ? totals[opp.id] : undefined
      if (f !== undefined && a !== undefined) score = `${f}–${a}`
    }
  }

  return { match, kind, inHouse, title, opponentTeamId: opp?.team_id, outcome, score }
}

export interface TeamMatchFilter {
  kind?: TeamMatchKind
  sport?: MatchType
  tournamentId?: string
  /** Only matches starting at or after / before these instants. */
  from?: string
  to?: string
}

/**
 * The team's upcoming (scheduled, soonest first) and played (newest
 * first) matches, up to 50 of each, from `GET /matches?team_id=…`. A
 * scheduled match whose kickoff has passed still counts as upcoming until
 * it's scored, the same as everywhere else.
 */
export function useTeamMatches(teamId: string | undefined, filter: TeamMatchFilter = {}) {
  const base = {
    team_id: [teamId!],
    ...(filter.kind ? { kind: filter.kind } : {}),
    ...(filter.sport ? { match_type: [filter.sport] } : {}),
    ...(filter.tournamentId ? { tournament_id: filter.tournamentId } : {}),
    limit: MAX_PAGE,
  }
  const upcoming = useQuery({
    queryKey: ['team-matches', teamId, 'upcoming', filter],
    enabled: !!teamId,
    queryFn: async (): Promise<SearchMatch[]> => {
      const { data, error } = await fetchClient.GET('/matches', {
        params: { query: { ...base, status: 'scheduled', sort: 'asc' } },
      })
      if (error || !data) throw new Error('Failed to load matches')
      return data.items
    },
  })
  const played = useQuery({
    queryKey: ['team-matches', teamId, 'played', filter],
    enabled: !!teamId,
    queryFn: async (): Promise<SearchMatch[]> => {
      const { data, error } = await fetchClient.GET('/matches', {
        params: {
          query: {
            ...base,
            status: 'completed',
            sort: 'desc',
            ...(filter.from ? { from: filter.from } : {}),
            ...(filter.to ? { to: filter.to } : {}),
          },
        },
      })
      if (error || !data) throw new Error('Failed to load matches')
      return data.items
    },
  })
  return { upcoming, played }
}

/** `[from, to]` ISO bounds of a calendar year in the viewer's time zone. */
export function yearBounds(year: number): { from: string; to: string } {
  return {
    from: new Date(year, 0, 1).toISOString(),
    to: new Date(year + 1, 0, 1).toISOString(),
  }
}

/** Group played matches by month, newest first ("NOVEMBER"). */
export function byMonth(views: TeamMatchView[]): { label: string; views: TeamMatchView[] }[] {
  const out: { label: string; views: TeamMatchView[] }[] = []
  for (const v of views) {
    const d = new Date(v.match.starts_at)
    const label = format(d, d.getFullYear() === new Date().getFullYear() ? 'MMMM' : 'MMMM yyyy').toUpperCase()
    const last = out[out.length - 1]
    if (last?.label === label) last.views.push(v)
    else out.push({ label, views: [v] })
  }
  return out
}
