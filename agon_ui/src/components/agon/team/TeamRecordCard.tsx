import { Link } from 'react-router-dom'
import { ChevronRight } from 'lucide-react'
import type { components } from '@/types/api'
import { recordFigures, winRate } from '@/lib/teamSummary'

type TeamSummary = components['schemas']['TeamSummary']
type TeamRecord = components['schemas']['TeamRecord']
type MatchType = TeamSummary['sport']

/**
 * The team's record in one sport against other teams (league, cup and
 * friendly; squad games have no W/D/L), all time: played, W–D–L, win rate
 * and a W/D/L bar, then the sport's own scoreline figures (goals, runs, …).
 * Straight from `TeamSummary.record`. Renders nothing before the first
 * result against another team.
 */
export function TeamRecordCard({
  summary,
  record = summary?.record,
  sport = summary?.sport,
  scope = 'League · Cup · Friendlies',
  seeAll,
  showEmpty = false,
}: {
  summary?: TeamSummary
  /** The record to show (default: the summary's league + cup + friendly). */
  record?: TeamRecord
  sport?: MatchType
  /** What the record covers, top right. */
  scope?: string
  /** A "See all N matches ›" footer. */
  seeAll?: { to: string; count: number }
  /** Show zeros rather than nothing before the first result. */
  showEmpty?: boolean
}) {
  if (!record || !sport) return null
  if (record.played === 0 && !showEmpty) return null
  const rate = winRate(record)
  const pct = (n: number) => (record.played === 0 ? '0%' : `${(n / record.played) * 100}%`)
  const figures = recordFigures(sport, record)

  return (
    <section
      aria-label="Team record"
      className="flex flex-col gap-3.5 rounded-[20px] border border-banner-tint-border bg-banner-tint p-[18px]"
    >
      <div className="flex items-baseline justify-between text-banner-tint-muted-foreground">
        <span className="text-[11px] font-bold tracking-wider">RECORD</span>
        <span className="text-xs font-semibold">{scope}</span>
      </div>

      <div className="grid grid-cols-[1fr_1.5fr_1fr] gap-2">
        <div>
          <div className="font-display text-[30px] leading-none font-extrabold">{record.played}</div>
          <div className="text-xs text-banner-tint-muted-foreground">Played</div>
        </div>
        <div>
          <div className="font-display text-[30px] leading-none font-extrabold">
            {record.won}
            <span className="text-banner-tint-muted-foreground">
              –{record.drawn}–{record.lost}
            </span>
          </div>
          <div className="text-xs text-banner-tint-muted-foreground">W–D–L</div>
        </div>
        <div>
          <div className="font-display text-[30px] leading-none font-extrabold">
            {rate === null ? '–' : `${rate}%`}
          </div>
          <div className="text-xs text-banner-tint-muted-foreground">Win rate</div>
        </div>
      </div>

      <div className="flex h-2 overflow-hidden rounded-full" aria-hidden>
        <div className="bg-success" style={{ width: pct(record.won) }} />
        <div className="bg-muted-foreground/50" style={{ width: pct(record.drawn) }} />
        <div className="bg-destructive" style={{ width: pct(record.lost) }} />
      </div>

      {figures.length > 0 && (
        <div className="grid grid-cols-2 gap-x-2 gap-y-3 border-t border-banner-tint-border pt-3.5">
          {figures.map((f) => (
            <div key={f.label}>
              <div className="font-display text-xl font-extrabold">{f.value}</div>
              <div className="text-xs text-banner-tint-muted-foreground">{f.label}</div>
            </div>
          ))}
        </div>
      )}
      {seeAll && (
        <Link
          to={seeAll.to}
          className="-mb-1 flex items-center justify-between border-t border-banner-tint-border pt-3 text-sm font-semibold text-primary"
        >
          See all {seeAll.count} {seeAll.count === 1 ? 'match' : 'matches'}
          <ChevronRight className="size-4" />
        </Link>
      )}
    </section>
  )
}
