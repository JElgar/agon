import type { components } from '../types/api'
import { goalContributions } from './liveScore'
import { sideDisplayName } from './members'
import { headlineBySide, matchHeadline, setLine, setsBySide } from './score'
import type { MatchType } from './sports'

type Match = components['schemas']['SearchMatch']

export function yearRange(year: number) {
  // Match search accepts inclusive bounds. Use the player's local calendar
  // for the request, monthly chart and fixture dates alike.
  return {
    from: new Date(year, 0, 1).toISOString(),
    to: new Date(new Date(year + 1, 0, 1).getTime() - 1).toISOString(),
  }
}

function fixture(m: Match, sideId: string) {
  const opponent = m.sides.find((s) => s.id !== sideId)
  return {
    id: m.id,
    date: new Date(m.starts_at).toLocaleDateString('en-GB', {
      day: 'numeric',
      month: 'short',
      year: 'numeric',
    }),
    opponent:
      sideDisplayName(opponent) ||
      opponent?.roster_preview?.map((p) => p.name).join(' & ') ||
      opponent?.name ||
      m.name,
  }
}

function footballGame(m: Match, userId: string, sideId: string) {
  const score = m.confirmed_score?.score
  if (score?.type !== 'Football' || !score.goals?.length) return
  const entries = goalContributions(score.goals, m, score.players).filter((p) => p.userId === userId)
  const goals = entries.reduce((sum, p) => sum + p.goals, 0)
  const assists = entries.reduce((sum, p) => sum + p.assists, 0)
  if (!goals && !assists) return
  const other = m.sides.find((s) => s.id !== sideId)
  const result =
    other && m.sides.length === 2 ? [score.score[sideId] ?? 0, score.score[other.id] ?? 0].join('–') : ''
  return { ...fixture(m, sideId), result, goals, assists, total: goals + assists }
}

function squashWin(m: Match, sideId: string) {
  const score = m.confirmed_score?.score
  const played = setsBySide(score)
  if (!score || !played || m.sides.length !== 2) return
  const us = m.sides.find((s) => s.id === sideId)
  const them = m.sides.find((s) => s.id !== sideId)
  if (!us || !them) return
  const ours = played[us.id],
    theirs = played[them.id]
  if (!ours?.length || ours.length !== theirs?.length) return
  const games = headlineBySide(score)
  const shown = matchHeadline(m, score)
  return {
    ...fixture(m, sideId),
    result: shown[us.id] + '–' + shown[them.id],
    games: games[us.id] - games[them.id],
    points: ours.reduce((sum, n, i) => sum + n - theirs[i], 0),
    scores: setLine(score, [us, them]),
  }
}

export interface SportSeason {
  sport: MatchType
  played: number
  wins: number
  draws: number
  months: number[]
  streak: number
  run: number
}

export function buildAnnual(matches: Match[], userId: string, year: number) {
  const sports = new Map<MatchType, SportSeason>()
  const teammates = new Map<string, number>()
  let football: ReturnType<typeof footballGame>
  let squash: ReturnType<typeof squashWin>
  const seen = new Set<string>()
  // Earliest performance wins an exact tie, independent of pagination order.
  const ordered = [...matches].sort(
    (a, b) => Date.parse(a.starts_at) - Date.parse(b.starts_at) || a.id.localeCompare(b.id),
  )
  for (const m of ordered) {
    const when = new Date(m.starts_at)
    if (!m.confirmed_score || !m.viewer_lineup || when.getFullYear() !== year || seen.has(m.id)) continue
    seen.add(m.id)
    const { side_id, teammate_user_ids } = m.viewer_lineup
    const sport = m.match_type
    const season = sports.get(sport) ?? {
      sport,
      played: 0,
      wins: 0,
      draws: 0,
      months: Array(12).fill(0),
      streak: 0,
      run: 0,
    }
    const winner = m.confirmed_score.winner_side_id
    const won = winner === side_id
    season.played++
    season.months[when.getMonth()]++
    if (won) season.wins++
    if (!winner) season.draws++
    season.run = won ? season.run + 1 : 0
    season.streak = Math.max(season.streak, season.run)
    sports.set(sport, season)

    if (sport === 'football') {
      for (const id of teammate_user_ids) teammates.set(id, (teammates.get(id) ?? 0) + 1)
      const game = footballGame(m, userId, side_id)
      if (game && (!football || game.total > football.total)) football = game
    }
    if (sport === 'squash' && won) {
      const game = squashWin(m, side_id)
      if (
        game &&
        (!squash ||
          game.games > squash.games ||
          (game.games === squash.games && game.points > squash.points))
      )
        squash = game
    }
  }
  const seasons = [...sports.values()].sort(
    (a, b) => b.played - a.played || a.sport.localeCompare(b.sport),
  )
  const teammate = [...teammates].sort((a, b) => b[1] - a[1])[0]
  return {
    year,
    seasons,
    football,
    squash,
    played: seen.size,
    wins: seasons.reduce((sum, s) => sum + s.wins, 0),
    draws: seasons.reduce((sum, s) => sum + s.draws, 0),
    duo: teammate && teammate[1] > 1 ? { id: teammate[0], count: teammate[1] } : undefined,
  }
}
export type Annual = ReturnType<typeof buildAnnual>
