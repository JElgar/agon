import type { components } from '@/types/api'
import { Link } from 'react-router-dom'
import { cn } from '@/lib/utils'
import { Avatar } from '@/components/agon/Avatar'
import { contributionColumns, rankByContributions, rowWinPct } from '@/lib/teamLeaderboard'

type TeamLeaderboard = components['schemas']['TeamLeaderboard']

/**
 * A short ranked player list from a team leaderboard, for previews (the
 * team page, Friendlies, Squad games): ranked by the sport's own counters
 * (goals + assists for football, …) with a column each, and appearances
 * and win rate under each name. #1 gets a gold ring, the viewer's row is
 * tinted, and anyone who played for the team without being a member is
 * tagged RINGER. Rows open the player's profile. The full, sortable board
 * is `SortableLeaderboard`.
 */
export function LeaderboardTable({
  leaderboard,
  limit,
}: {
  leaderboard: TeamLeaderboard
  limit?: number
}) {
  const sport = leaderboard.sport
  const cols = contributionColumns(sport)
  const ranked = rankByContributions(leaderboard.rows, sport)
  const rows = limit ? ranked.slice(0, limit) : ranked

  if (rows.length === 0) {
    return (
      <p className="px-4 py-6 text-center text-sm text-muted-foreground">
        No matches counted here yet.
      </p>
    )
  }

  return (
    <div>
      <div className="flex gap-3 px-4 pt-2 pb-2 text-[11px] font-bold tracking-wider text-muted-foreground">
        <span className="w-5">#</span>
        <span className="flex-1">PLAYER</span>
        {cols.map((c) => (
          <span key={c.header} className="w-7 text-right">
            {c.header}
          </span>
        ))}
      </div>
      {rows.map((row, i) => (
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
            className={cn('size-9 text-xs', i === 0 && 'ring-2 ring-warning ring-offset-2 ring-offset-card')}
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
            <span className="block text-xs text-muted-foreground">
              {row.played} {row.played === 1 ? 'app' : 'apps'} · {rowWinPct(row)}% won
            </span>
          </span>
          {cols.map((c, ci) => (
            <span
              key={c.header}
              className={cn(
                'w-7 text-right font-display text-base font-extrabold',
                ci === 1 && 'text-success',
              )}
            >
              {c.value(row)}
            </span>
          ))}
        </Link>
      ))}
    </div>
  )
}
