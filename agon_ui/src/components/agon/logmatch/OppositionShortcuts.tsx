import type { components } from '@/types/api'
import { cn } from '@/lib/utils'

type TeamListItem = components['schemas']['TeamListItem']
type TeamResultItem = components['schemas']['TeamResultItem']

/** Recent opponents offered as one-tap picks. */
const MAX_RECENT = 3

/**
 * One-tap opposition picks for a team's new match: the teams it has played
 * recently (newest first, from its summary's results) and "In-house" — the
 * same team on both sides, which the flow then asks side names and colours
 * for. Anything else is still found with the Opposition card's team search.
 */
export function OppositionShortcuts({
  team,
  recent,
  current,
  onPick,
}: {
  team: TeamListItem
  recent: TeamResultItem[]
  current: TeamListItem | null
  onPick: (team: TeamListItem) => void
}) {
  const seen = new Set<string>()
  const opponents: TeamListItem[] = []
  for (const r of recent) {
    const id = r.opponent?.team_id
    if (!id || id === team.id || seen.has(id)) continue
    seen.add(id)
    opponents.push({ id, name: r.opponent?.name ?? 'Team', follower_count: 0, is_followed_by_me: false })
    if (opponents.length === MAX_RECENT) break
  }

  const chip = (t: TeamListItem, label: string) => (
    <button
      key={label}
      type="button"
      aria-pressed={current?.id === t.id}
      onClick={() => onPick(t)}
      className={cn(
        'h-9 rounded-full border px-3.5 text-sm font-semibold',
        current?.id === t.id ? 'border-foreground bg-foreground text-background' : 'bg-card',
      )}
    >
      {label}
    </button>
  )

  return (
    <div className="flex flex-col gap-2">
      {opponents.length > 0 && (
        <span className="px-1 text-[11px] font-bold tracking-wider text-muted-foreground">
          PLAYED RECENTLY
        </span>
      )}
      <div className="flex flex-wrap gap-2">
        {opponents.map((t) => chip(t, t.name))}
        {chip(team, 'In-house')}
      </div>
    </div>
  )
}
