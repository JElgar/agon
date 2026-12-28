import { UsersRound } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { useCurrentUserId } from '@/hooks/useCurrentUserId'
import { useLiveContext, useLiveQueue } from '@/hooks/useLiveScore'
import { countOverlaps, dismissOverlaps, eventKind, type OverlapNotice as Overlap } from '@/lib/liveQueue'
import { memberName } from '@/lib/members'
import type { components } from '@/types/api'

type Match = components['schemas']['Match']

const NOUNS: Partial<Record<string, string>> = {
  Goal: 'goal',
  Point: 'point',
  Delivery: 'ball',
  Card: 'card',
  Substitution: 'substitution',
  Foul: 'foul',
  Fault: 'fault',
  PenaltyShootoutKick: 'penalty',
}

/** "this goal", "these 3 points", or "these 2 events" when they're mixed. */
function describe(overlaps: Overlap[]): string {
  const kinds = new Set(overlaps.map((o) => eventKind(o.event)))
  const noun = (kinds.size === 1 && NOUNS[eventKind(overlaps[0].event)]) || 'event'
  if (overlaps.length === 1) return `this ${noun}`
  return `these ${overlaps.length} ${noun === 'penalty' ? 'penalties' : `${noun}s`}`
}

/** Tells the scorer what someone else recorded at the same moment they did:
 *  what was counted once, and what the two of them saw differently. */
export function OverlapNotice({ match }: { match: Match }) {
  const ctx = useLiveContext()
  const { record } = useLiveQueue(match.id)
  const myId = useCurrentUserId()
  const overlaps = record?.overlaps ?? []
  if (!overlaps.length) return null

  const by = new Set(overlaps.map((o) => o.recordedBy))
  const [only] = by
  const player = match.players.find((p) => p.member.type === 'User' && p.member.user_id === only)
  const who =
    by.size > 1 ? 'Other scorers' : only === myId ? 'You' : player ? memberName(player.member) : 'Someone else'
  const where = who === 'You' ? ' on another device' : ''
  const same = overlaps.filter((o) => o.same)
  const differs = overlaps.filter((o) => !o.same)

  return (
    <div role="status" className="flex flex-col gap-2 rounded-xl border bg-muted px-4 py-3 text-sm">
      <div className="flex items-start gap-2">
        <UsersRound className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
        <div className="flex flex-col gap-1">
          {same.length > 0 && (
            <p>
              {who} already recorded {describe(same)}
              {where}, so {same.length === 1 ? "it's" : "they're"} counted once.
            </p>
          )}
          {differs.length > 0 && (
            <p>
              {who} recorded {describe(differs)} differently{where}. Both versions are in the score, so check it's right.
            </p>
          )}
        </div>
      </div>
      <div className="flex justify-end gap-2">
        {same.length > 0 && (
          <Button size="sm" variant="ghost" onClick={() => void countOverlaps(ctx, match.id)}>
            Count mine as well
          </Button>
        )}
        <Button size="sm" variant="outline" onClick={() => dismissOverlaps(ctx, match.id)}>
          OK
        </Button>
      </div>
    </div>
  )
}
