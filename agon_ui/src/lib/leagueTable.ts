import type { components } from '@/types/api'
import { headlineBySide } from '@/lib/score'
import type { TournamentMatchSummary } from '@/lib/tournaments'
import type { TeamOutcome } from '@/lib/teamSummary'

type Tournament = components['schemas']['Tournament']

export interface LeagueRow {
  teamId: string
  name: string
  played: number
  won: number
  drawn: number
  lost: number
  goalsFor: number
  goalsAgainst: number
  points: number
}

/** The two team sides of a league match, if both are teams. */
function teamSides(m: TournamentMatchSummary) {
  const [a, b] = m.sides
  return a?.team_id && b?.team_id ? [a, b] : null
}

/** Team id → name, from the sides of a league's matches. */
export function teamNames(matches: TournamentMatchSummary[]): Map<string, string> {
  const out = new Map<string, string>()
  for (const m of matches) for (const s of m.sides) if (s.team_id) out.set(s.team_id, s.team_name ?? s.name ?? 'Team')
  return out
}

/**
 * The league table over `matches` (confirmed results only), in the same
 * order as `GET /tournaments/{id}/standings`: points, then team id. Goals
 * are summed from the headline score (none for cricket).
 */
export function leagueTable(
  tournament: Pick<Tournament, 'points_win' | 'points_draw' | 'points_loss'>,
  matches: TournamentMatchSummary[],
): LeagueRow[] {
  const names = teamNames(matches)
  const rows = new Map<string, LeagueRow>()
  const row = (id: string) => {
    let r = rows.get(id)
    if (!r) {
      r = { teamId: id, name: names.get(id) ?? 'Team', played: 0, won: 0, drawn: 0, lost: 0, goalsFor: 0, goalsAgainst: 0, points: 0 }
      rows.set(id, r)
    }
    return r
  }
  for (const m of matches) {
    const sides = teamSides(m)
    if (!sides || !m.confirmed_score) continue
    const totals = headlineBySide(m.confirmed_score.score)
    const winner = m.confirmed_score.winner_side_id
    for (const [us, them] of [sides, [sides[1], sides[0]]]) {
      const r = row(us.team_id!)
      r.played++
      r.goalsFor += totals[us.id] ?? 0
      r.goalsAgainst += totals[them.id] ?? 0
      if (!winner) {
        r.drawn++
        r.points += tournament.points_draw
      } else if (winner === us.id) {
        r.won++
        r.points += tournament.points_win
      } else {
        r.lost++
        r.points += tournament.points_loss
      }
    }
  }
  return [...rows.values()].sort((a, b) => b.points - a.points || a.teamId.localeCompare(b.teamId))
}

/**
 * `teamId`'s position after each matchday it has a result in, from the
 * table over every confirmed match up to and including that round.
 */
export function positionByMatchday(
  tournament: Pick<Tournament, 'points_win' | 'points_draw' | 'points_loss'>,
  matches: TournamentMatchSummary[],
  teamId: string,
): { round: number; position: number }[] {
  const rounds = [...new Set(matches.filter((m) => m.confirmed_score).map((m) => m.round))].sort(
    (a, b) => a - b,
  )
  const out: { round: number; position: number }[] = []
  for (const round of rounds) {
    const upTo = matches.filter((m) => m.round <= round)
    const table = leagueTable(tournament, upTo)
    const at = table.findIndex((r) => r.teamId === teamId)
    if (at >= 0) out.push({ round, position: at + 1 })
  }
  return out
}

/** The team's last results in `matches`, newest first. */
export function leagueForm(matches: TournamentMatchSummary[], teamId: string): TeamOutcome[] {
  return matches
    .filter((m) => m.confirmed_score && m.sides.some((s) => s.team_id === teamId))
    .sort((a, b) => b.starts_at.localeCompare(a.starts_at))
    .map((m) => {
      const ours = m.sides.find((s) => s.team_id === teamId)!
      const w = m.confirmed_score!.winner_side_id
      return !w ? 'drawn' : w === ours.id ? 'won' : 'lost'
    })
}
