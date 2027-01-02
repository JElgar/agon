import { sideDisplayName } from '@/lib/members'
import { matchHeadline } from '@/lib/score'
import type { Tournament, TournamentMatchSummary } from '@/lib/tournaments'
import type { components } from '@/types/api'

type StandingsRow = components['schemas']['TournamentStandingsRow']

export interface TournamentResult {
  label: 'Champions' | 'Champion' | 'Most wins' | 'Tied on wins' | 'Tied on points'
  name: string
  detail: string
  /** The entrants at the top: a team or squad team id, or a player's. */
  entrantIds: string[]
}

/** How a finished tournament ended: the final's winner for a knockout, else
 *  whoever tops the table. Null when there's nothing to name, such as a final
 *  with no winner or a table with no wins. */
export function tournamentResult(
  tournament: Tournament,
  matches: TournamentMatchSummary[],
  standings: StandingsRow[],
  nameOf: (entrantId: string) => string | undefined,
): TournamentResult | null {
  if (tournament.status !== 'completed') return null
  if (tournament.format === 'knockout') return knockoutResult(tournament, matches)

  const rotating = tournament.format === 'rotating'
  const score = (r: StandingsRow) => (rotating ? [r.won] : [r.points, r.won])
  const beats = (a: StandingsRow, b: StandingsRow) => {
    const [x, y] = [score(a), score(b)]
    const i = x.findIndex((v, k) => v !== y[k])
    return i >= 0 && x[i] > y[i]
  }
  const top = standings.filter((r) => !standings.some((other) => beats(other, r)))
  if (top.length === 0 || top[0].won === 0) return null
  const names = top.map((r) => r.display_name ?? nameOf(r.entrant_id))
  if (names.some((n) => !n)) return null
  const entrantIds = top.map((r) => r.entrant_id)
  const { won, played, points } = top[0]
  if (top.length > 1) {
    return {
      label: rotating ? 'Tied on wins' : 'Tied on points',
      name: top.length > 3 ? `${top.length} ${rotating ? 'players' : 'teams'}` : joinNames(names as string[]),
      detail: rotating ? `${plural(won, 'win')} each` : `${plural(points, 'point')} each`,
      entrantIds,
    }
  }
  return {
    label: rotating ? 'Most wins' : 'Champions',
    name: names[0] as string,
    detail: rotating
      ? `${plural(won, 'win')} from ${plural(played, 'round')}`
      : `${plural(points, 'point')} from ${plural(played, 'game')}`,
    entrantIds,
  }
}

function knockoutResult(
  tournament: Tournament,
  matches: TournamentMatchSummary[],
): TournamentResult | null {
  const lastRound = Math.max(...matches.map((m) => m.round))
  const final = matches.find((m) => m.round === lastRound)
  const winnerId = final?.confirmed_score?.winner_side_id
  const winner = final?.sides.find((s) => s.id === winnerId)
  const loser = final?.sides.find((s) => s.id !== winnerId)
  const name = winner && sideDisplayName(winner)
  if (!final || !winner || !loser || !name) return null
  const score = final.confirmed_score?.score
  const totals = score
    ? matchHeadline({ match_type: tournament.match_type, format: tournament.match_format }, score)
    : {}
  const loserName = sideDisplayName(loser) ?? 'the other side'
  return {
    label: tournament.match_type === 'football' ? 'Champions' : 'Champion',
    name,
    detail: score
      ? `Beat ${loserName} ${totals[winner.id] ?? 0} – ${totals[loser.id] ?? 0} in the final`
      : `Beat ${loserName} in the final`,
    entrantIds: winner.team_id ? [winner.team_id] : [],
  }
}

function joinNames(names: string[]): string {
  return names.length < 2
    ? (names[0] ?? '')
    : `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`
}

function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? '' : 's'}`
}
