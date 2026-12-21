import type { ReactNode } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { format } from 'date-fns'
import { Check, ChevronDown, ChevronLeft, ChevronRight } from 'lucide-react'
import { cn } from '@/lib/utils'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { RankedBadge } from '@/components/agon/RankedBadge'
import { KIND_LABEL, OUTCOME_BADGE, OUTCOME_LETTER, type TeamMatchKind } from '@/lib/teamSummary'
import type { TeamMatchView } from '@/lib/teamMatches'

/**
 * A team sub-page's header: back arrow (to `backTo`, or history), an
 * optional small line above the title (usually the team's name) and one
 * below it.
 */
export function SubpageHeader({
  backTo,
  backLabel = 'Back to team',
  eyebrow,
  title,
  subtitle,
  leading,
  trailing,
}: {
  backTo?: string
  backLabel?: string
  eyebrow?: ReactNode
  title: ReactNode
  subtitle?: ReactNode
  /** Shown between the back arrow and the title (e.g. the team crest). */
  leading?: ReactNode
  trailing?: ReactNode
}) {
  const navigate = useNavigate()
  return (
    <header className="-ml-2 flex items-center gap-1.5">
      <button
        type="button"
        aria-label={backLabel}
        onClick={() => (backTo ? navigate(backTo) : navigate(-1))}
        className="flex size-11 shrink-0 items-center justify-center rounded-full hover:bg-accent/60"
      >
        <ChevronLeft className="size-5" />
      </button>
      {leading}
      <div className="min-w-0 flex-1">
        {eyebrow && <div className="truncate text-[13px] text-muted-foreground">{eyebrow}</div>}
        <h1 className="truncate font-display text-[22px] leading-tight font-extrabold">{title}</h1>
        {subtitle && <div className="truncate text-[13px] text-muted-foreground">{subtitle}</div>}
      </div>
      {trailing}
    </header>
  )
}

export interface FilterOption<T extends string> {
  value: T
  label: string
  /** Shown on the right of the option (a count, dates, …). */
  hint?: ReactNode
}

/**
 * A full-width dropdown field with a small caps label — the design's
 * SHOWING / COUNTING / SEASON pickers.
 */
export function FilterSelect<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string
  value: T
  options: FilterOption<T>[]
  onChange: (value: T) => void
}) {
  const current = options.find((o) => o.value === value)
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          className="flex h-11 w-full items-center gap-2.5 rounded-[14px] border border-input bg-card px-3.5 text-left text-[15px] font-semibold"
        >
          <span className="text-xs font-bold tracking-wider text-muted-foreground">{label}</span>
          <span className="min-w-0 flex-1 truncate">{current?.label}</span>
          <ChevronDown className="size-4 text-muted-foreground" />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="start"
        className="w-[var(--radix-dropdown-menu-trigger-width)] rounded-2xl p-0"
      >
        {options.map((o) => (
          <DropdownMenuItem
            key={o.value}
            onSelect={() => onChange(o.value)}
            className={cn(
              'flex h-12 items-center gap-2.5 rounded-none border-t px-3.5 first:border-t-0',
              o.value === value && 'bg-accent/60 font-bold',
            )}
          >
            <span className="min-w-0 flex-1 truncate">{o.label}</span>
            {o.hint !== undefined && (
              <span className="text-xs text-muted-foreground">{o.hint}</span>
            )}
            {o.value === value && <Check className="size-4" />}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

const KIND_TAG_CLASS: Record<TeamMatchKind, string> = {
  league: 'bg-foreground text-warning',
  cup: 'bg-warning/25 text-foreground',
  friendly: 'bg-accent text-accent-foreground',
  squad: 'bg-muted text-muted-foreground',
  pickup: 'bg-muted text-muted-foreground',
}

/** A match's kind for the team (League / Cup / Friendly / Squad game). */
export function KindTag({ kind }: { kind: TeamMatchKind }) {
  return (
    <span
      className={cn(
        'shrink-0 rounded-full px-2 py-0.5 text-[11px] font-bold whitespace-nowrap',
        KIND_TAG_CLASS[kind],
      )}
    >
      {KIND_LABEL[kind]}
    </span>
  )
}

/** A small calendar tile: weekday, day, month. */
export function DateTile({ iso, className }: { iso: string; className?: string }) {
  const d = new Date(iso)
  return (
    <span
      className={cn(
        'flex h-[50px] w-[46px] shrink-0 flex-col items-center justify-center rounded-xl bg-banner-tint text-accent-foreground',
        className,
      )}
      aria-hidden
    >
      <span className="text-[9px] font-bold tracking-wider">{format(d, 'EEE').toUpperCase()}</span>
      <span className="font-display text-base leading-tight font-extrabold">{format(d, 'd')}</span>
      <span className="text-[9px] font-bold tracking-wider">{format(d, 'MMM').toUpperCase()}</span>
    </span>
  )
}

/** A W/D/L tile, or "–" for an in-house game with no team result. */
export function ResultTile({ view }: { view: TeamMatchView }) {
  return (
    <span
      className={cn(
        'flex size-8 shrink-0 items-center justify-center rounded-[9px] font-display text-sm font-extrabold',
        view.outcome ? OUTCOME_BADGE[view.outcome] : 'bg-muted text-muted-foreground',
      )}
    >
      {view.outcome ? OUTCOME_LETTER[view.outcome] : '–'}
    </span>
  )
}

/** A card holding rows divided by hairlines. */
export function RowCard({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div className={cn('flex flex-col divide-y overflow-hidden rounded-[20px] border bg-card', className)}>
      {children}
    </div>
  )
}

/** A played match: result tile, title, kind / ranked / date, score. */
export function ResultRow({ view, showKind = true }: { view: TeamMatchView; showKind?: boolean }) {
  return (
    <Link
      to={`/matches/${view.match.id}`}
      className="flex items-center gap-3 px-4 py-[11px] transition-colors hover:bg-accent/40"
    >
      <ResultTile view={view} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm font-semibold">{view.title}</span>
        <span className="mt-0.5 flex min-w-0 items-center gap-1.5 overflow-hidden">
          {showKind && <KindTag kind={view.kind} />}
          {view.match.ranked && <RankedBadge className="h-5 px-2 text-[10.5px]" />}
          <span className="truncate text-xs text-muted-foreground">
            {matchDateLabel(view)}
          </span>
        </span>
      </span>
      {view.score && <span className="font-display text-lg font-extrabold">{view.score}</span>}
      <ChevronRight className="size-4 shrink-0 text-muted-foreground/60" />
    </Link>
  )
}

/** An upcoming match: date tile, title, kind / ranked / time. */
export function UpcomingRow({
  view,
  showKind = true,
  trailing,
}: {
  view: TeamMatchView
  showKind?: boolean
  trailing?: ReactNode
}) {
  return (
    <Link
      to={`/matches/${view.match.id}`}
      className="flex items-center gap-3 px-4 py-3 transition-colors hover:bg-accent/40"
    >
      <DateTile iso={view.match.starts_at} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm font-semibold">{view.title}</span>
        <span className="mt-0.5 flex min-w-0 items-center gap-1.5 overflow-hidden">
          {showKind && <KindTag kind={view.kind} />}
          {view.match.ranked && <RankedBadge className="h-5 px-2 text-[10.5px]" />}
          <span className="truncate text-xs text-muted-foreground">
            {upcomingSub(view)}
          </span>
        </span>
      </span>
      {trailing ?? <ChevronRight className="size-4 shrink-0 text-muted-foreground/60" />}
    </Link>
  )
}

function roundLabel(view: TeamMatchView): string | null {
  const t = view.match.tournament
  if (!t) return null
  return t.format === 'league' ? `MD${t.round + 1}` : `R${t.round + 1}`
}

/** "Sat 8 Nov · MD9" */
function matchDateLabel(view: TeamMatchView): string {
  const round = roundLabel(view)
  return [format(new Date(view.match.starts_at), 'EEE d MMM'), round].filter(Boolean).join(' · ')
}

/** "MD10 · 10:30" */
function upcomingSub(view: TeamMatchView): string {
  const round = roundLabel(view)
  return [round, format(new Date(view.match.starts_at), 'HH:mm')].filter(Boolean).join(' · ')
}

/** A section with a heading and an optional link on the right. */
export function Section({
  title,
  action,
  children,
}: {
  title: ReactNode
  action?: ReactNode
  children: ReactNode
}) {
  return (
    <section className="flex flex-col gap-2.5">
      <div className="flex items-center justify-between gap-2 px-1">
        <h2 className="font-display text-lg font-bold">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  )
}

/** The blue "See all ›" link used in section headers. */
export function SeeAll({ to, children = 'See all ›' }: { to: string; children?: ReactNode }) {
  return (
    <Link to={to} className="shrink-0 text-sm font-semibold text-primary">
      {children}
    </Link>
  )
}
