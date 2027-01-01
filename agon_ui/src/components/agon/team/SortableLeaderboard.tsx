import { useState } from 'react'
import { Link } from 'react-router-dom'
import type { components } from '@/types/api'
import { cn } from '@/lib/utils'
import { Avatar } from '@/components/agon/Avatar'
import { contributionColumns, rowWinPct, WIN_RATE_MIN_APPS } from '@/lib/teamLeaderboard'

type TeamLeaderboard = components['schemas']['TeamLeaderboard']
type TeamLeaderboardRow = components['schemas']['TeamLeaderboardRow']

interface Column {
  key: string
  header: string
  label: string
  value: (row: TeamLeaderboardRow) => number
  display: (row: TeamLeaderboardRow) => string
}

/**
 * The whole leaderboard as one table: the sport's own counters (goals and
 * assists for football, runs and wickets for cricket, …), then Apps and
 * Win%. Each header is a sort button with a small triangle: tap to rank by
 * that column (highest first), tap again to flip it. Win% only ranks
 * players with 5+ appearances; anyone with fewer shows "–" and sorts last.
 * Ties fall back to appearances. A thin stacked bar under each name shows
 * goals then assists (the sport's counters) against the top contributor.
 * #1 gets a gold ring, the viewer's row is tinted, and
 * ringers are tagged.
 */
export function SortableLeaderboard({ leaderboard }: { leaderboard: TeamLeaderboard }) {
  const counters: Column[] = contributionColumns(leaderboard.sport).map((c) => ({
    key: c.header,
    header: c.header,
    label: c.label,
    value: c.value,
    display: (r) => String(c.value(r)),
  }))
  const columns: Column[] = [
    ...counters,
    {
      key: 'apps',
      header: 'APPS',
      label: 'appearances',
      value: (r) => r.played,
      display: (r) => String(r.played),
    },
    {
      key: 'win',
      header: 'WIN%',
      label: 'win rate',
      // Under 5 apps doesn't rank: below everyone who qualifies.
      value: (r) => (r.played >= WIN_RATE_MIN_APPS ? rowWinPct(r) : -1),
      display: (r) => (r.played >= WIN_RATE_MIN_APPS ? `${rowWinPct(r)}%` : '–'),
    },
  ]
  const [sort, setSort] = useState<{ key: string; desc: boolean }>({
    key: columns[0].key,
    desc: true,
  })
  const active = columns.find((c) => c.key === sort.key) ?? columns[0]
  const rows = leaderboard.rows.slice().sort((a, b) => {
    const d = active.value(b) - active.value(a)
    return (sort.desc ? d : -d) || b.played - a.played
  })

  // The bar under each name is the player's contributions, stacked: the
  // sport's first counter (goals) then its second (assists), scaled to the
  // top contributor. It stays the same whichever column is sorted.
  const total = (r: TeamLeaderboardRow) => counters.reduce((n, c) => n + c.value(r), 0)
  const maxTotal = Math.max(1, ...rows.map(total))

  const pick = (key: string) =>
    setSort((s) => (s.key === key ? { key, desc: !s.desc } : { key, desc: true }))

  if (rows.length === 0) {
    return (
      <p className="px-4 py-6 text-center text-sm text-muted-foreground">
        No matches counted here yet.
      </p>
    )
  }

  return (
    <table className="w-full table-fixed border-collapse text-left">
      <colgroup>
        <col className="w-8" />
        <col />
        {columns.map((c) => (
          <col key={c.key} className={c.header.length > 2 ? 'w-[48px]' : 'w-9'} />
        ))}
        <col className="w-2" />
      </colgroup>
      <thead>
        <tr className="text-[11px] font-bold tracking-wider text-muted-foreground">
          <th scope="col" className="py-2.5 pl-3">
            #
          </th>
          <th scope="col" className="py-2.5 pl-1">
            PLAYER
          </th>
          {columns.map((c) => {
            const on = c.key === sort.key
            return (
              <th
                key={c.key}
                scope="col"
                aria-sort={on ? (sort.desc ? 'descending' : 'ascending') : 'none'}
                className="py-1"
              >
                <button
                  type="button"
                  onClick={() => pick(c.key)}
                  aria-label={`Sort by ${c.label}`}
                  className={cn(
                    'ml-auto flex h-9 items-center justify-end gap-0.5 rounded-md px-0.5 tracking-wider',
                    on ? 'text-foreground' : 'hover:text-foreground',
                  )}
                >
                  {c.header}
                  <Triangle state={on ? (sort.desc ? 'desc' : 'asc') : 'off'} />
                </button>
              </th>
            )
          })}
          <th aria-hidden />
        </tr>
      </thead>
      <tbody>
        {rows.map((row, i) => (
          <tr key={row.user_id} className={cn('border-t', row.is_me && 'bg-banner-tint')}>
            <td className="py-2.5 pl-3 font-display text-base font-extrabold">{i + 1}</td>
            <td className="py-2.5 pl-1">
              <Link to={`/users/${row.user_id}`} className="flex min-w-0 items-center gap-2.5">
                <Avatar
                  name={row.name || 'Player'}
                  imageUrl={row.profile_image?.image_url}
                  size="lg"
                  className={cn(
                    'size-8 shrink-0 text-[11px]',
                    i === 0 && 'ring-2 ring-warning ring-offset-2 ring-offset-card',
                  )}
                  imagePx={32}
                />
                <span className="min-w-0 flex-1">
                  <span className="flex min-w-0 items-center gap-1">
                    <span className="truncate text-sm font-semibold">
                      {row.name || 'Deleted player'}
                      {row.is_me ? ' (you)' : ''}
                    </span>
                    {!row.is_member && (
                      <span
                        title="Ringer: played for the team without being a member"
                        className="shrink-0 rounded-full border border-dashed border-muted-foreground/60 px-1 text-[9px] leading-[13px] font-bold tracking-wide text-muted-foreground"
                      >
                        RINGER
                      </span>
                    )}
                  </span>
                  <span className="mt-1.5 flex h-1.5 overflow-hidden rounded-full bg-muted" aria-hidden>
                    {counters.map((c, ci) => (
                      <span
                        key={c.key}
                        className={ci === 0 ? 'bg-primary' : 'bg-success'}
                        style={{ width: `${(c.value(row) / maxTotal) * 100}%` }}
                      />
                    ))}
                  </span>
                </span>
              </Link>
            </td>
            {columns.map((c) => (
              <td
                key={c.key}
                className={cn(
                  'py-2.5 text-right font-display text-[15px] font-extrabold tabular-nums',
                  c.key === sort.key ? 'text-foreground' : 'text-muted-foreground',
                )}
              >
                {c.display(row)}
              </td>
            ))}
            <td />
          </tr>
        ))}
      </tbody>
    </table>
  )
}

/** ▼ (highest first) on the sorted column, ▲ when flipped, a faint ▼ elsewhere. */
function Triangle({ state }: { state: 'desc' | 'asc' | 'off' }) {
  return (
    <svg
      viewBox="0 0 10 10"
      aria-hidden
      className={cn(
        'size-2.5 shrink-0',
        state === 'off' ? 'text-muted-foreground/40' : 'text-primary',
        state === 'asc' && 'rotate-180',
      )}
    >
      <path d="M1.5 3h7L5 8z" fill="currentColor" />
    </svg>
  )
}
