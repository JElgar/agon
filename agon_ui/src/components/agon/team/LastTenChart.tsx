import type { components } from '@/types/api'
import { headlineBySide } from '@/lib/score'
import { cn } from '@/lib/utils'

type TeamResultItem = components['schemas']['TeamResultItem']

const DOT: Record<TeamResultItem['outcome'], string> = {
  won: 'bg-success',
  drawn: 'bg-muted-foreground',
  lost: 'bg-destructive',
}

/**
 * Goals scored (up) and conceded (down) in the team's last ten results,
 * oldest on the left, with a W/D/L dot under each — from
 * `TeamSummary.recent_results`. Renders nothing for a sport without a
 * headline score (cricket) or before the first result.
 */
export function LastTenChart({ results }: { results: TeamResultItem[] }) {
  const bars = results
    .slice(0, 10)
    .reverse()
    .flatMap((r) => {
      if (!r.confirmed_score) return []
      const totals = headlineBySide(r.confirmed_score.score)
      const forGoals = totals[r.side_id]
      if (forGoals === undefined) return []
      const against = Math.max(
        0,
        ...Object.entries(totals)
          .filter(([side]) => side !== r.side_id)
          .map(([, n]) => n),
      )
      return [{ id: r.match_id, f: forGoals, a: against, outcome: r.outcome }]
    })
  if (bars.length === 0) return null
  const max = Math.max(1, ...bars.flatMap((b) => [b.f, b.a]))
  const h = (n: number) => `${(n / max) * 100}%`
  const label = bars.map((b) => `${b.f}–${b.a}`).join(', ')

  return (
    <section className="flex flex-col gap-2.5">
      <h2 className="px-1 font-display text-lg font-bold">Last {bars.length}</h2>
      <div className="rounded-[20px] border bg-card p-4">
        <div className="mb-3 flex gap-4 text-xs text-muted-foreground">
          <span className="flex items-center gap-1.5">
            <span className="size-2.5 rounded-[3px] bg-primary" />
            Scored
          </span>
          <span className="flex items-center gap-1.5">
            <span className="size-2.5 rounded-[3px] bg-muted-foreground/40" />
            Conceded
          </span>
        </div>
        <div
          role="img"
          aria-label={`Scored and conceded, oldest first: ${label}`}
          className="flex h-[120px] gap-2"
        >
          {bars.map((b) => (
            <div key={b.id} className="flex flex-1 flex-col items-center">
              <div className="flex w-full flex-1 items-end justify-center">
                <div className="w-3.5 rounded-t-[3px] bg-primary" style={{ height: h(b.f) }} />
              </div>
              <div className="h-px w-full bg-border" />
              <div className="flex w-full flex-1 items-start justify-center">
                <div
                  className="w-3.5 rounded-b-[3px] bg-muted-foreground/40"
                  style={{ height: h(b.a) }}
                />
              </div>
              <div className={cn('mt-1.5 size-1.5 rounded-full', DOT[b.outcome])} />
            </div>
          ))}
        </div>
      </div>
    </section>
  )
}
