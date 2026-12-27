import type { components } from '@/types/api'
import { memberName, type ScorePlayers, sideDisplayName } from './members'
import type { CricketFormat } from './matchFormat'

export type CricketDelivery = components['schemas']['CricketDelivery']
export type NextBallContext = components['schemas']['NextBallContext']
export type CricketExtraKind = components['schemas']['CricketExtraKind']
export type CricketDismissalKind = components['schemas']['CricketDismissalKind']
export type CricketBattingEntry = components['schemas']['CricketBattingEntry']
export type CricketBowlingEntry = components['schemas']['CricketBowlingEntry']
export type CricketScore = components['schemas']['CricketScore']
export type CricketScoreInnings = components['schemas']['CricketScoreInnings']
export type Overs = components['schemas']['Overs']
export type CricketLiveEvent = components['schemas']['CricketLiveEvent']
type LiveEvent = components['schemas']['LiveEvent']
type Score = components['schemas']['Score']
type Match = components['schemas']['Match']
type MatchPlayer = components['schemas']['MatchPlayer']
type FeedMatch = components['schemas']['FeedMatch']
type SearchMatch = components['schemas']['SearchMatch']
/** Anything with an optional `players` list — see `members.ts`'s `MatchLike`
 *  for why `FeedMatch`/`SearchMatch` need their own explicit branches. */
type MatchLike = { players?: MatchPlayer[] } | FeedMatch | SearchMatch

/** Narrows a match's score to its cricket variant — innings plus, while a
 *  match is actually being live-scored, the bounded recent-ball window and
 *  next-ball context (see `Score`'s doc comment on the backend for why it's
 *  one shape, live or finished, confirmed or not). `null` when there's no
 *  score yet or it's the plain totals-only shape a manually-logged (not
 *  live-scored) cricket result degrades to (see `Score::Simple`'s doc
 *  comment on the backend). */
export function cricketScoreFrom(score: Score | null | undefined): Extract<Score, { type: 'Cricket' }> | null {
  if (!score || score.type !== 'Cricket') return null
  return score
}

/** A match's per-innings totals (plus whatever per-player detail they carry)
 *  straight off its score — `null` if there's no score yet or it's not
 *  `Cricket`. The same accessor for both the live in-progress view and a
 *  finished match's confirmed/pending score, now that they're the same
 *  shape (see `cricketScoreFrom`). */
export function cricketInningsFor(score: Score | null | undefined): CricketScoreInnings[] | null {
  return cricketScoreFrom(score)?.innings ?? null
}

/** A cricket innings (batting/bowling cards, totals) with its ball-by-ball
 *  log folded back in from the live event log — what the match detail page
 *  builds for the scorecard/run-rate graph, since a match's score itself
 *  only ever carries a bounded recent-deliveries window (see
 *  `inningsDeliveriesFromEvents`). */
export type CricketInningsWithDeliveries = CricketScoreInnings & { deliveries: CricketDelivery[] }

/** One innings' ball-by-ball log, recovered by segmenting the raw live event
 *  log on its `InningsStart`/`InningsEnd` markers. This is the durable
 *  source for a completed match's full run-progression graph — the score
 *  (`CricketScore.recent_deliveries`) only ever keeps a bounded window for
 *  the innings currently open (or just-finished), since that's all the live
 *  view itself needs; the event log has no such bound (one item per ball,
 *  not one item per match) and is safe to read in full regardless of match
 *  length. */
export interface InningsDeliveries {
  batting_side_id: string
  bowling_side_id: string
  deliveries: CricketDelivery[]
}

export function inningsDeliveriesFromEvents(events: LiveEvent[]): InningsDeliveries[] {
  const innings: InningsDeliveries[] = []
  let current: InningsDeliveries | null = null

  for (const record of events) {
    if (record.event.sport !== 'Cricket') continue
    // `event.sport`'s narrowing erases `kind` on the nested union (the same
    // openapi-typescript quirk as `Invitation.kind` in `lib/members.ts`) —
    // cast back to the real union to read it.
    const event = record.event as unknown as CricketLiveEvent
    if (event.kind === 'InningsStart') {
      // Close out anything left open without an explicit End, rather than
      // silently dropping it — mirrors `derive_state`'s fallback on the
      // backend (shouldn't normally happen).
      if (current) innings.push(current)
      current = {
        batting_side_id: event.batting_side_id,
        bowling_side_id: event.bowling_side_id,
        deliveries: [],
      }
    } else if (event.kind === 'Delivery' && current) {
      current.deliveries.push(event)
    } else if (event.kind === 'InningsEnd' && current) {
      innings.push(current)
      current = null
    }
  }
  if (current) innings.push(current)
  return innings
}

/** The minimal per-innings shape match-aggregate math and the state-of-game
 *  sentence need — a live `CricketScore.innings` and a confirmed one satisfy
 *  this structurally either way, so the same functions work on both. */
interface CricketInningsTotal {
  batting_side_id: string
  bowling_side_id: string
  runs: number
  wickets: number
  overs: Overs
}

/** Ditto, for the match-level progress shape: a detail's own state, or a
 *  finished match's confirmed score reframed as one (see
 *  `cricketProgressFromScore`) — it has no notion of "in progress", so it's
 *  always `awaiting_next_innings: true`. */
export interface CricketMatchProgress {
  innings: CricketInningsTotal[]
  awaiting_next_innings: boolean
}

/** Reframes a completed match's `CricketScore` as a `CricketMatchProgress` —
 *  there's no currently-open innings once the score is confirmed, so this is
 *  always "awaiting the next innings" (there won't be one). */
export function cricketProgressFromScore(score: CricketScore): CricketMatchProgress {
  return { innings: score.innings, awaiting_next_innings: true }
}

/** The innings currently being played, or `null` when the match hasn't
 *  started its first innings yet, or is between innings (see
 *  `CricketScore.awaiting_next_innings`) — `undefined` (no live data at all,
 *  shouldn't happen for a live-in-progress caller in practice) reads the
 *  same as "between innings", the more conservative of the two defaults. */
export function currentInnings(score: CricketScore): CricketScoreInnings | null {
  if (score.awaiting_next_innings ?? true) return null
  return score.innings[score.innings.length - 1] ?? null
}

/** Whether a delivery counts toward the over. Wides/no-balls don't under the
 *  standard rules, but a match format can configure either one to just count
 *  as a legal ball instead (see `CricketFormat.wide_is_extra_ball` /
 *  `no_ball_is_extra_ball`). */
export function isLegalDelivery(
  d: CricketDelivery,
  format: Pick<CricketFormat, 'wide_is_extra_ball' | 'no_ball_is_extra_ball'>,
): boolean {
  if (d.extra?.kind === 'wide') return !format.wide_is_extra_ball
  if (d.extra?.kind === 'no_ball') return !format.no_ball_is_extra_ball
  return true
}

/** "19.4" — the conventional overs-and-balls display, e.g. 4 balls into the
 *  20th over. */
export function formatOvers(overs: Overs): string {
  return `${overs.overs}.${overs.balls}`
}

/** Run rate so far, from an overs-and-balls count and the match's configured
 *  over length (6 for almost everything, 5 for The Hundred). */
export function runRate(runs: number, overs: Overs, ballsPerOver: number): number {
  const totalBalls = overs.overs * ballsPerOver + overs.balls
  return totalBalls > 0 ? (runs / totalBalls) * ballsPerOver : 0
}

/** One point on a run-progression graph: the cumulative state immediately
 *  after a delivery. `overDecimal` is a continuous x-axis value (whole overs
 *  plus a fraction of the current one, scaled by the format's
 *  `balls_per_over`) — a graph needs a single number to plot against, unlike
 *  `overs`'s exact whole-overs-plus-balls count. */
export interface RunProgressionPoint {
  overs: Overs
  overDecimal: number
  runs: number
  wickets: number
  /** True if this delivery was a wicket — for marking the point distinctly. */
  isWicket: boolean
}

/** Cumulative runs/wickets after each delivery, in order — the data behind a
 *  run-rate/worm graph. Only legal deliveries (per the match's format —
 *  wides/no-balls may or may not count, see `isLegalDelivery`) advance the
 *  overs count; extras still add to `runs` at the same over position as the
 *  previous legal ball. */
export function runProgression(
  deliveries: CricketDelivery[],
  format: Pick<CricketFormat, 'wide_is_extra_ball' | 'no_ball_is_extra_ball' | 'balls_per_over'>,
): RunProgressionPoint[] {
  let runs = 0
  let wickets = 0
  let legalBalls = 0
  return deliveries.map((d) => {
    const extraRuns = d.extra?.runs ?? 0
    runs += d.runs_off_bat + extraRuns
    if (isLegalDelivery(d, format)) legalBalls += 1
    if (d.wicket) wickets += 1
    const overs = Math.floor(legalBalls / format.balls_per_over)
    const balls = legalBalls % format.balls_per_over
    return {
      overs: { overs, balls },
      overDecimal: overs + balls / format.balls_per_over,
      runs,
      wickets,
      isWicket: !!d.wicket,
    }
  })
}

/** This over's deliveries out of a score's bounded recent-deliveries window
 *  (`CricketScore.recent_deliveries`) — everything recorded
 *  against the latest over index (we assign `over`/`ball` ourselves on
 *  submit, so this is a simple filter rather than a rolling window). */
export function currentOverDeliveries(recentDeliveries: CricketDelivery[]): CricketDelivery[] {
  const latestOver = recentDeliveries.reduce((max, d) => Math.max(max, d.over), 0)
  return recentDeliveries.filter((d) => d.over === latestOver)
}

/** Short chip label for a delivery in the "this over" row, e.g. "4", "W",
 *  "·", "wd", "1lb". */
export function deliveryChipLabel(d: CricketDelivery): string {
  if (d.wicket) return 'W'
  if (d.extra) {
    const suffix: Record<CricketExtraKind, string> = {
      wide: 'wd',
      no_ball: 'nb',
      bye: 'b',
      leg_bye: 'lb',
      penalty: 'pen',
    }
    return d.extra.runs > 1 ? `${d.extra.runs}${suffix[d.extra.kind]}` : suffix[d.extra.kind]
  }
  return d.runs_off_bat === 0 ? '·' : String(d.runs_off_bat)
}

/** Whether a chip should read as a "big" event (boundary/wicket) for styling. */
export function isChipHighlighted(d: CricketDelivery): 'boundary' | 'wicket' | null {
  if (d.wicket) return 'wicket'
  if (!d.extra && (d.runs_off_bat === 4 || d.runs_off_bat === 6)) return 'boundary'
  return null
}

const DISMISSAL_LABEL: Record<CricketDismissalKind, string> = {
  bowled: 'Bowled',
  caught: 'Caught',
  leg_before_wicket: 'LBW',
  run_out: 'Run out',
  stumped: 'Stumped',
  hit_wicket: 'Hit wicket',
  retired_out: 'Retired out',
  retired_hurt: 'Retired hurt',
}

export function dismissalLabel(kind: CricketDismissalKind): string {
  return DISMISSAL_LABEL[kind]
}

/** Dismissal kinds a bowler is credited for (matches the backend's
 *  `dismissal_credited_to_bowler`) — used to auto-fill/hide the bowler field
 *  in the wicket dialog. */
export function creditsBowler(kind: CricketDismissalKind): boolean {
  return (
    kind === 'bowled' ||
    kind === 'caught' ||
    kind === 'leg_before_wicket' ||
    kind === 'stumped' ||
    kind === 'hit_wicket'
  )
}

/** Total runs scored by each side across every completed innings so far —
 *  the input to a final result once the match is done (sums across both
 *  innings for a two-innings-per-side format, not just the latest one). */
export function matchTotalsBySide(state: CricketMatchProgress): Record<string, number> {
  const totals: Record<string, number> = {}
  for (const innings of state.innings) {
    totals[innings.batting_side_id] = (totals[innings.batting_side_id] ?? 0) + innings.runs
  }
  return totals
}

/** Wickets a batting side still has in hand, against its own roster size
 *  (players registered on that side, minus one — the last batter has no
 *  partner left to bat with), falling back to the standard 10 if the roster
 *  looks too small to make sense of (e.g. not fully set up). Shared by the
 *  state-of-game sentence and the target-reached popup so both quote the
 *  same margin. */
export function wicketsInHand(
  match: Pick<Match, 'sides'> & Partial<Pick<Match, 'players'>>,
  battingSideId: string,
  wicketsLost: number,
): number {
  const rosterSize = (match.players ?? []).filter((p) => p.side_id === battingSideId).length
  const maxWickets = rosterSize > 1 ? rosterSize - 1 : 10
  return Math.max(maxWickets - wicketsLost, 0)
}

/** Whether the innings currently open is the match's last (the one with a
 *  fixed target) and the batting side's match aggregate has now passed the
 *  bowling side's — i.e. the chase is won. Unlike overs running out (see
 *  `oversComplete` in `CricketLiveScoringPage`, unambiguous and auto-ended),
 *  reaching the target doesn't have one obviously right next step — some
 *  scorers still want the over played out to a natural finish — so this is
 *  just the detection; the live scoring page turns it into a popup with both
 *  choices. `null` when the open innings isn't the decider, or the target
 *  hasn't been reached (yet). */
export function targetReached(
  match: Pick<Match, 'sides'> & Partial<Pick<Match, 'players'>>,
  score: CricketScore,
  format: Pick<CricketFormat, 'innings_per_side'>,
): {
  battingSideId: string
  bowlingSideId: string
  target: number
  battingTotal: number
  wicketsRemaining: number
} | null {
  if (score.awaiting_next_innings ?? true) return null
  const quota = match.sides.length * format.innings_per_side
  if (score.innings.length !== quota) return null

  const open = score.innings[score.innings.length - 1]
  const totals = matchTotalsBySide({ innings: score.innings, awaiting_next_innings: false })
  const battingTotal = totals[open.batting_side_id] ?? 0
  const bowlingTotal = totals[open.bowling_side_id] ?? 0
  const target = bowlingTotal + 1
  if (battingTotal < target) return null

  return {
    battingSideId: open.batting_side_id,
    bowlingSideId: open.bowling_side_id,
    target,
    battingTotal,
    wicketsRemaining: wicketsInHand(match, open.batting_side_id, open.wickets),
  }
}

/**
 * A one-line summary of where the match stands:
 *   - Mid-match, once the bowling side has a score on the board to compare
 *     against: who's ahead on the match aggregate ("England lead by 30 runs").
 *   - In the match's final innings: the run target for the side chasing
 *     ("England need 200 to win").
 *   - Once every innings the format allows has been played: the result
 *     ("England won by 4 wickets" / "Australia won by 100 runs" / "Match
 *     tied").
 * `null` when none of these apply yet — e.g. the match's very first innings,
 * with nothing yet to lead or chase.
 *
 * The wickets margin is "wickets not yet lost" against the batting side's
 * own roster size (players registered on that side, minus one — the last
 * batter has no partner left to bat with), falling back to the standard 10
 * if the roster looks too small to make sense of (e.g. not fully set up).
 *
 * A win is only reported by wickets when the chasing side's innings ended
 * *before* using its full over allocation — i.e. they got there with
 * balls to spare. If both sides batted out their complete overs quota, the
 * "wickets in hand" framing doesn't mean anything (nobody was chasing down
 * a target mid-over); that's reported as a runs margin instead, same as the
 * side batting first finishing ahead.
 */
export function cricketStateDescription(
  match: Pick<Match, 'sides'> & Partial<Pick<Match, 'players'>>,
  state: CricketMatchProgress,
  format: Pick<CricketFormat, 'innings_per_side' | 'overs_per_innings'>,
): string | null {
  if (state.innings.length === 0) return null
  const quota = match.sides.length * format.innings_per_side
  const totals = matchTotalsBySide(state)

  const open = state.awaiting_next_innings ? null : state.innings[state.innings.length - 1]
  if (open) {
    const battingTotal = totals[open.batting_side_id] ?? 0
    const bowlingTotal = totals[open.bowling_side_id] ?? 0

    // Only the match's final innings has a fixed target — every earlier
    // innings (including any the batting side has already had, in a
    // multi-innings format) is done, so what's left to chase is known.
    if (state.innings.length === quota) {
      const runsNeeded = bowlingTotal + 1 - battingTotal
      if (runsNeeded <= 0) return null
      return `${sideNameFor(match, open.batting_side_id)} need ${runsNeeded} to win`
    }

    // Not the decider yet — show who's ahead on the match aggregate, once
    // the bowling side actually has a score on the board to compare against
    // (there's nothing to lead in the match's very first innings).
    const bowlingHasBatted = state.innings
      .slice(0, -1)
      .some((i) => i.batting_side_id === open.bowling_side_id)
    if (!bowlingHasBatted) return null
    const diff = battingTotal - bowlingTotal
    if (diff === 0) return 'Scores level'
    const leadingSideId = diff > 0 ? open.batting_side_id : open.bowling_side_id
    const margin = Math.abs(diff)
    return `${sideNameFor(match, leadingSideId)} lead by ${margin} run${margin === 1 ? '' : 's'}`
  }

  if (!state.awaiting_next_innings || state.innings.length < quota) return null
  const last = state.innings[state.innings.length - 1]
  const battingTotal = totals[last.batting_side_id] ?? 0
  const bowlingTotal = totals[last.bowling_side_id] ?? 0
  if (battingTotal === bowlingTotal) return 'Match tied'

  const oversAllUsed =
    format.overs_per_innings != null &&
    last.overs.overs >= format.overs_per_innings &&
    last.overs.balls === 0

  if (battingTotal > bowlingTotal && !oversAllUsed) {
    // No roster (a feed card's `FeedMatch` never carries one) → `wicketsInHand`
    // falls back to the standard 11-a-side assumption rather than under-count.
    const remaining = wicketsInHand(match, last.batting_side_id, last.wickets)
    return `${sideNameFor(match, last.batting_side_id)} won by ${remaining} wicket${remaining === 1 ? '' : 's'}`
  }
  const winnerSideId = battingTotal > bowlingTotal ? last.batting_side_id : last.bowling_side_id
  const margin = Math.abs(battingTotal - bowlingTotal)
  return `${sideNameFor(match, winnerSideId)} won by ${margin} run${margin === 1 ? '' : 's'}`
}

/** How much a chasing side still needs, for the feed card's live "Need N
 *  runs from M balls" line — the same target-chase math `cricketStateDescription`
 *  derives its "need N to win" sentence from, plus the balls remaining in the
 *  format's over allocation (which that sentence doesn't surface). `null`
 *  whenever `cricketStateDescription` would have nothing to say about a
 *  target (not the decider innings, target already reached/passed, or the
 *  format has no fixed overs limit to count balls remaining against). */
export function chaseInfoFromState(
  match: Pick<Match, 'sides'>,
  state: CricketMatchProgress,
  format: Pick<CricketFormat, 'innings_per_side' | 'overs_per_innings' | 'balls_per_over'>,
): { runsNeeded: number; ballsRemaining: number } | null {
  if (state.awaiting_next_innings) return null
  const quota = match.sides.length * format.innings_per_side
  if (state.innings.length !== quota) return null

  const open = state.innings[state.innings.length - 1]
  const totals = matchTotalsBySide(state)
  const battingTotal = totals[open.batting_side_id] ?? 0
  const bowlingTotal = totals[open.bowling_side_id] ?? 0
  const runsNeeded = bowlingTotal + 1 - battingTotal
  if (runsNeeded <= 0) return null
  if (format.overs_per_innings == null) return null

  const totalBalls = format.overs_per_innings * format.balls_per_over
  const ballsBowled = open.overs.overs * format.balls_per_over + open.overs.balls
  const ballsRemaining = totalBalls - ballsBowled
  if (ballsRemaining <= 0) return null
  return { runsNeeded, ballsRemaining }
}

/** The match's best batting/bowling performance across every innings played
 *  so far, for a finished match's feed-card "Top bat"/"Top bowler" tiles.
 *  Top bat is the highest individual score; top bowler is the most wickets,
 *  tie-broken by fewest runs conceded. An entry whose player id doesn't
 *  resolve to a name (see `playerNameFor`) is skipped rather than shown with
 *  a placeholder — on a feed/search card's trimmed match type that's the same
 *  "can't resolve → omit" contract `playerNameFor` itself uses. `null` when
 *  no resolvable entry exists at all for that column. */
export function topCricketPerformers(
  score: CricketScore,
  match: MatchLike,
): {
  topBat: { name: string; runs: number; balls: number } | null
  topBowler: { name: string; wickets: number; runsConceded: number } | null
} {
  let topBat: { name: string; runs: number; balls: number } | null = null
  let topBowler: { name: string; wickets: number; runsConceded: number } | null = null

  for (const innings of score.innings) {
    for (const b of innings.batting ?? []) {
      if (topBat && b.runs <= topBat.runs) continue
      const name = playerNameFor(match, b.player_id, score.players)
      if (name) topBat = { name, runs: b.runs, balls: b.balls_faced }
    }
    for (const bo of innings.bowling ?? []) {
      const better =
        !topBowler ||
        bo.wickets > topBowler.wickets ||
        (bo.wickets === topBowler.wickets && bo.runs_conceded < topBowler.runsConceded)
      if (!better) continue
      const name = playerNameFor(match, bo.player_id, score.players)
      if (name) topBowler = { name, wickets: bo.wickets, runsConceded: bo.runs_conceded }
    }
  }
  return { topBat, topBowler }
}

/** Display name for a side id: its name, or a neutral fallback. */
export function sideNameFor(match: Pick<Match, 'sides'>, sideId: string): string {
  return sideDisplayName(match.sides.find((s) => s.id === sideId)) ?? 'This side'
}

/** Player display name for a match-scoped player id — `null` if it can't be
 *  resolved (same "can't resolve → null, let the caller decide how to
 *  degrade" contract as football's `playerNameFor` in `lib/liveScore.ts`).
 *
 *  Checks `scorePlayers` first — `CricketScore.players`, resolved
 *  server-side for exactly the ids a score references (see its backend doc
 *  comment) — since that's the only source a feed/search card's trimmed
 *  match type has at all (it never carries a `players` list). Falls back to
 *  scanning the match's own roster, always present on the full `Match` type
 *  a detail view uses. */
export function playerNameFor(
  match: MatchLike,
  playerId: string | undefined | null,
  scorePlayers?: ScorePlayers,
): string | null {
  if (!playerId) return null
  const resolved = scorePlayers?.[playerId]
  if (resolved) return resolved.name
  const players = ('players' in match && match.players) || []
  const player = players.find((p) => p.member.id === playerId)
  return player ? memberName(player.member) : null
}

// `NextBallContext` (who's on strike/bowling for the next delivery) is now
// folded server-side, incrementally, as part of `CricketScore` (see
// `CricketScore.next_ball_context` and the backend's `apply_delivery`) — no
// client-side replay needed for the online case. An offline-scoring client
// will need its own local copy of that same incremental fold (applied to its
// not-yet-synced queue) when that's built; it isn't yet, so there's nothing
// here today.
