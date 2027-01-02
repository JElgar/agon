import type { components } from '@/types/api'
import { footballScoreFrom, liveClockLabel } from '@/lib/liveScore'
import { sideDisplayName } from '@/lib/members'
import { displayScore, matchHeadline } from '@/lib/score'
import { resolveSideColour } from '@/lib/sideColours'
import type { OverlayState } from './overlay'

type Match = components['schemas']['Match']
type Score = components['schemas']['Score']

/**
 * The banner contents for a match right now. `liveScore` is the polled live
 * score; before it arrives (or once the match has a stored result) the
 * match's own confirmed/pending score is used. Sports with no running
 * tally (cricket) show 0 and their names only.
 */
export function overlayForMatch(
  match: Match,
  liveScore: Score | null | undefined,
  now: Date = new Date(),
): OverlayState {
  const [a, b] = match.sides
  const stored = displayScore(match)?.score
  const score = liveScore ?? stored
  const tally = score ? matchHeadline(match, score) : {}
  const football = footballScoreFrom(liveScore)
  return {
    home: sideDisplayName(a) ?? 'Home',
    away: sideDisplayName(b) ?? 'Away',
    homeScore: tally[a?.id ?? ''] ?? 0,
    awayScore: tally[b?.id ?? ''] ?? 0,
    homeColour: resolveSideColour(a),
    awayColour: resolveSideColour(b),
    clock: football ? liveClockLabel(football, now) : '',
  }
}
