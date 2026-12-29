import { Link } from 'react-router-dom'
import { ChevronRight } from 'lucide-react'
import type { components } from '@/types/api'
import { Avatar } from '@/components/agon/Avatar'
import { sportLabel } from '@/lib/sports'
import { formatMatchDay, KIND_LABEL, useTeamSummary } from '@/lib/teamSummary'
import { TeamForm } from './TeamForm'

type TeamListItem = components['schemas']['TeamListItem']

/**
 * A "Your teams" card on the Teams tab: crest, name, the sports it plays and
 * its last five results, then its next match. Everything past the name
 * comes from the team's stats summary (`useTeamSummary`, the same cached
 * query the team page uses); while it loads, or if the stats store is
 * unavailable, the card falls back to the follower count and no next row.
 */
export function TeamOverviewCard({ team }: { team: TeamListItem }) {
  const summary = useTeamSummary(team.id).data
  const sports = summary?.sports ?? []
  const next = summary?.next_match

  const sub =
    sports.length > 0
      ? sports.map(sportLabel).join(' · ') +
        (summary?.layout === 'squad' ? ' · squad games' : '')
      : `${team.follower_count.toLocaleString()} ${team.follower_count === 1 ? 'follower' : 'followers'}`

  return (
    <div className="flex flex-col rounded-[20px] border bg-card">
      <Link
        to={`/teams/${team.id}`}
        className="flex items-center gap-3 rounded-t-[20px] p-4 transition-colors hover:bg-accent/40"
      >
        <Avatar
          name={team.name}
          imageUrl={team.logo?.image_url}
          size="xl"
          className="size-[52px] rounded-2xl text-[17px]"
          imagePx={52}
        />
        <div className="min-w-0 flex-1">
          <div className="truncate text-base font-bold">{team.name}</div>
          <div className="mt-1 flex items-center gap-2">
            {summary && <TeamForm results={summary.recent_results} />}
            <span className="truncate text-xs text-muted-foreground">{sub}</span>
          </div>
        </div>
        <ChevronRight className="size-5 shrink-0 text-muted-foreground" />
      </Link>

      {next && (
        <Link
          to={`/matches/${next.match_id}`}
          className="flex items-center gap-2.5 rounded-b-[20px] border-t px-4 py-3 transition-colors hover:bg-accent/40"
        >
          <span className="w-9 text-[11px] font-bold tracking-wider text-muted-foreground">
            NEXT
          </span>
          <span className="min-w-0 flex-1 truncate text-[13px] font-semibold">
            {formatMatchDay(next.starts_at)} ·{' '}
            {next.opponent?.name ? `vs ${next.opponent.name}` : next.name}
          </span>
          <span className="shrink-0 text-xs font-semibold text-muted-foreground">
            {KIND_LABEL[next.kind]}
          </span>
        </Link>
      )}
    </div>
  )
}
