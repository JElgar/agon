import type { components } from '@/types/api'
import { finishedGames, gamePointLabel, racketFormat, racketScoreFrom, scoredInSets, type RacketFormat, type RacketScore } from '@/lib/racket'

type Match = components['schemas']['Match']
type Score = components['schemas']['Score']
type LiveEventInput = components['schemas']['LiveEventInput']
type RacketPointKind = components['schemas']['RacketPointKind']
type RacketLiveEvent = components['schemas']['TennisLiveEvent'] | components['schemas']['BadmintonLiveEvent']

export interface TimelinePoint {
  occurredAt: string
  /** The side that won it. */
  sideId: string
  playerId?: string
  /** The side that served, when the event says. */
  serverSideId?: string
  /** How it ended, when a tennis scorer says. */
  pointKind?: RacketPointKind
  /** Tennis: played on a second serve. */
  secondServe?: boolean
  /** The game's score after it, in the match's side order. Absent for the
   *  point that wins an ordinary tennis game. */
  score?: [string, string]
  /** The most it won: the game, the set or the match. */
  wins?: 'game' | 'set' | 'match'
}

export interface TimelineGame {
  key: string
  title: string
  /** Tennis: the set it belongs to, counted from 1. */
  set?: number
  /** In the match's side order: the points in a rally game or a match
   *  tiebreak, the games in the set after any other tennis game. */
  score: [number, number]
  /** Absent while it is being played, or if it was left unfinished. */
  winnerSideId?: string
  points: TimelinePoint[]
}

interface TimedEvent {
  occurred_at: string
  event: LiveEventInput
}

/** A racket sport's points, oldest first, grouped into games. `scores[i]` is
 *  the score after `events[i]`. */
export function pointsByGame(match: Match, events: TimedEvent[], scores: Score[]): TimelineGame[] {
  const sideIds: [string, string] = [match.sides[0]?.id ?? '', match.sides[1]?.id ?? '']
  const games: TimelineGame[] = []
  let secondServe = false
  events.forEach((timed, i) => {
    const before = scores[i - 1]
    // The score ignores anything recorded after the match is won.
    if (before && 'winner_side_id' in before && before.winner_side_id) return
    // The generated type for a sport's event drops its `kind`.
    const event = timed.event as unknown as RacketLiveEvent
    if (event.kind === 'Fault') {
      secondServe = true
      return
    }

    const after = racketScoreFrom(scores[i])
    if (!after) return
    const format = racketFormat(after.type, match.format)
    const step = scoredInSets(after)
      ? setStep(sideIds, racketScoreFrom(before), after, event.side_id, format)
      : gameStep(sideIds, racketScoreFrom(before), after, format)

    let game = games.at(-1)
    if (game?.key !== step.key) {
      game = { key: step.key, title: step.title, set: step.set, score: step.gameScore, points: [] }
      games.push(game)
    }
    game.score = step.gameScore
    if (step.wins) game.winnerSideId = event.side_id
    game.points.push({
      occurredAt: timed.occurred_at,
      sideId: event.side_id,
      playerId: event.player_id,
      serverSideId: 'server_side_id' in event ? event.server_side_id : undefined,
      pointKind: 'point_kind' in event ? event.point_kind : undefined,
      secondServe,
      score: step.pointScore,
      wins: step.wins,
    })
    secondServe = false
  })
  return games
}

/** Where one point falls, and what it did to the score. */
interface Step {
  key: string
  title: string
  set?: number
  gameScore: [number, number]
  pointScore?: [string, string]
  wins?: TimelinePoint['wins']
}

function gameStep(
  [a, b]: [string, string],
  before: RacketScore | null,
  after: RacketScore,
  format: RacketFormat,
): Step {
  const game = before ? finishedGames(before) : 0
  const score: [number, number] = [after.games[a]?.[game] ?? 0, after.games[b]?.[game] ?? 0]
  return {
    key: String(game),
    title: `Game ${game + 1}`,
    gameScore: score,
    // The point that wins a tennis game has no 15, 30, 40 to read as.
    pointScore:
      format.points_per_game === 4 && finishedGames(after) > game
        ? undefined
        : [gamePointLabel(score[0], score[1], format), gamePointLabel(score[1], score[0], format)],
    wins: after.winner_side_id ? 'match' : finishedGames(after) > game ? 'game' : undefined,
  }
}

function setStep(
  [a, b]: [string, string],
  before: RacketScore | null,
  after: RacketScore,
  winner: string,
  format: RacketFormat,
): Step {
  const setsFinished = (score: RacketScore | null) =>
    Object.values(score?.sets_won ?? {}).reduce((sum, won) => sum + won, 0)
  const set = setsFinished(before)
  const gamesIn = (score: RacketScore | null, side: string) => score?.sets[side]?.[set] ?? 0
  const gameNumber = gamesIn(before, a) + gamesIn(before, b) + 1

  // Winning a game clears its points.
  const gameWon = Object.keys(after.game_points).length === 0
  const setWon = setsFinished(after) > set
  const tiebreak = after.tiebreak || !!before?.tiebreak
  const matchTiebreak =
    tiebreak && format.final_set_match_tiebreak && !!format.sets_to_win && set === 2 * (format.sets_to_win - 1)

  const points = (side: string) =>
    gameWon ? (before?.game_points[side] ?? 0) + (side === winner ? 1 : 0) : (after.game_points[side] ?? 0)
  const [pa, pb] = [points(a), points(b)]

  return {
    key: `${set}-${gameNumber}`,
    title: matchTiebreak ? 'Match tiebreak' : tiebreak ? 'Tiebreak' : `Game ${gameNumber}`,
    set: set + 1,
    gameScore: matchTiebreak ? [pa, pb] : [gamesIn(after, a), gamesIn(after, b)],
    pointScore: gameWon && !tiebreak ? undefined : [gamePointLabel(pa, pb, format, tiebreak), gamePointLabel(pb, pa, format, tiebreak)],
    wins: after.winner_side_id ? 'match' : setWon ? 'set' : gameWon ? 'game' : undefined,
  }
}
