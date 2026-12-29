import type { components } from '@/types/api'
import { cn } from '@/lib/utils'
import { OUTCOME_BADGE, OUTCOME_LETTER } from '@/lib/teamSummary'

type TeamResultItem = components['schemas']['TeamResultItem']

/**
 * A team's last few results as W/D/L badges, newest first. `sm` is the Teams
 * tab card's inline strip; `lg` is the team page's form card.
 */
export function TeamForm({
  results,
  size = 'sm',
  limit = 5,
}: {
  results: TeamResultItem[]
  size?: 'sm' | 'lg'
  limit?: number
}) {
  const shown = results.slice(0, limit)
  if (shown.length === 0) return null
  return (
    <ol className={cn('flex', size === 'lg' ? 'gap-1.5' : 'gap-[3px]')} aria-label="Form">
      {shown.map((r) => (
        <li
          key={r.match_id}
          title={`${r.name}${r.opponent?.name ? ` vs ${r.opponent.name}` : ''}`}
          className={cn(
            'flex items-center justify-center font-display font-extrabold',
            size === 'lg' ? 'size-8 rounded-[9px] text-sm' : 'size-5 rounded-[6px] text-[10px]',
            OUTCOME_BADGE[r.outcome],
          )}
        >
          {OUTCOME_LETTER[r.outcome]}
        </li>
      ))}
    </ol>
  )
}
