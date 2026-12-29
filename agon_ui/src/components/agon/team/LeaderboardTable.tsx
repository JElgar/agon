import type { components } from '@/types/api'
import { Link } from 'react-router-dom'
import { cn } from '@/lib/utils'
import { Avatar } from '@/components/agon/Avatar'
import {
  contributionColumns,
  rankByContributions,
  rankByWinRate,
  rowWinPct,
} from '@/lib/teamLeaderboard'

type TeamLeaderboard = components['schemas']['TeamLeaderboard']
type TeamLeaderboardRow = components['schemas']['TeamLeaderboardRow']

export type LeaderboardView = 'contrib' | 'win'

/**
 * A ranked player table from a team leaderboard. `contrib` ranks by the
 * sport's own counters (goals + assists for football, …) with a column
 * each; `win` ranks by win rate (5+ appearances) with Apps and Win%.
 * #1 gets a gold ring, the viewer's row is tinted, and anyone who played
 * for the team without being a member is tagged RINGER. Rows open the
 * player's profile.
 */
export function LeaderboardTable({
  leaderboard,
  view = 'contrib',
  limit,
  showBars = false,
}: {
  leaderboard: TeamLeaderboard
  view?: LeaderboardView
  limit?: number
  /** Draw a contribution / win-rate bar under each name (the full page). */
  showBars?: boolean
}) {
  const sport = leaderboard.sport
  const cols = contributionColumns(sport)
  const ranked =
    view === 'contrib' ? rankByContributions(leaderboard.rows, sport) : rankByWinRate(leaderboard.rows)
  const rows = limit ? ranked.slice(0, limit) : ranked
  const headers = view === 'contrib' ? cols.map((c) => c.header) : ['APPS', 'WIN%']
  const total = (r: TeamLeaderboardRow) => cols.reduce((n, c) => n + c.value(r), 0)
  const max = Math.max(1, ...rows.map(total))

  if (rows.length === 0) {
    return (
      <p className="px-4 py-6 text-center text-sm text-muted-foreground">
        {view === 'win'
          ? 'No one has 5 or more appearances yet.'
          : 'No matches counted here yet.'}
      </p>
    )
  }

  return (
    <div>
      <div className="flex gap-3 px-4 pt-2 pb-2 text-[11px] font-bold tracking-wider text-muted-foreground">
        <span className="w-5">#</span>
        <span className="flex-1">PLAYER</span>
        {headers.map((h) => (
          <span key={h} className={cn('text-right', h.length > 2 ? 'w-10' : 'w-7')}>
            {h}
          </span>
        ))}
      </div>
      {rows.map((row, i) => {
        const values =
          view === 'contrib' ? cols.map((c) => c.value(row)) : [row.played, `${rowWinPct(row)}%`]
        return (
          <Link
            key={row.user_id}
            to={`/users/${row.user_id}`}
            className={cn(
              'flex items-center gap-3 border-t px-4 py-[11px] transition-colors hover:bg-accent/40',
              row.is_me && 'bg-banner-tint',
            )}
          >
            <span className="w-5 font-display text-base font-extrabold">{i + 1}</span>
            <Avatar
              name={row.name || 'Player'}
              imageUrl={row.profile_image?.image_url}
              size="lg"
              className={cn(
                'size-9 text-xs',
                i === 0 && 'ring-2 ring-warning ring-offset-2 ring-offset-card',
              )}
              imagePx={36}
            />
            <span className="min-w-0 flex-1">
              <span className="flex min-w-0 items-center gap-1.5">
                <span className="truncate text-sm font-semibold">
                  {row.name || 'Deleted player'}
                  {row.is_me ? ' (you)' : ''}
                </span>
                {!row.is_member && (
                  <span className="shrink-0 rounded-full border border-dashed border-muted-foreground/60 px-1.5 text-[10px] font-bold tracking-wide text-muted-foreground">
                    RINGER
                  </span>
                )}
              </span>
              {showBars ? (
                <span
                  className="mt-1.5 flex h-1.5 overflow-hidden rounded-full bg-muted"
                  aria-hidden
                >
                  {view === 'contrib' ? (
                    cols.map((c, ci) => (
                      <span
                        key={c.header}
                        className={ci === 0 ? 'bg-primary' : 'bg-success'}
                        style={{ width: `${(c.value(row) / max) * 100}%` }}
                      />
                    ))
                  ) : (
                    <span className="bg-success" style={{ width: `${rowWinPct(row)}%` }} />
                  )}
                </span>
              ) : (
                <span className="block text-xs text-muted-foreground">
                  {row.played} {row.played === 1 ? 'app' : 'apps'} · {rowWinPct(row)}% won
                </span>
              )}
            </span>
            {values.map((v, vi) => (
              <span
                key={vi}
                className={cn(
                  'text-right font-display text-base font-extrabold',
                  headers[vi].length > 2 ? 'w-10' : 'w-7',
                  view === 'contrib' && vi === 1 && 'text-success',
                  view === 'win' && vi === 0 && 'text-muted-foreground',
                )}
              >
                {v}
              </span>
            ))}
          </Link>
        )
      })}
    </div>
  )
}
