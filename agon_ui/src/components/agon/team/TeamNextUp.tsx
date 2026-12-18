import { Link } from 'react-router-dom'
import type { components } from '@/types/api'
import { Avatar } from '@/components/agon/Avatar'
import { Button } from '@/components/ui/button'
import { formatMatchDay, KIND_LABEL } from '@/lib/teamSummary'

type Team = components['schemas']['Team']
type TeamNextMatch = components['schemas']['TeamNextMatch']

/**
 * The team's next scheduled match (`TeamSummary.next_match`, squad games
 * included): the two crests, the opponent (or the match name for a squad
 * game), when, and what kind of match. Joining or replying happens on the
 * match page.
 */
export function TeamNextUp({ team, next }: { team: Team; next: TeamNextMatch }) {
  const opponent = next.opponent?.name
  return (
    <section className="flex flex-col gap-2.5">
      <h2 className="px-1 font-display text-lg font-bold">Next up</h2>
      <div className="flex flex-col gap-3 rounded-[20px] border bg-card p-4">
        <div className="flex items-center gap-2.5">
          <Avatar
            name={team.name}
            imageUrl={team.logo?.image_url}
            size="lg"
            className="size-9 rounded-xl text-xs"
            imagePx={36}
          />
          {opponent && (
            <>
              <span className="text-[13px] font-semibold text-muted-foreground">vs</span>
              <Avatar name={opponent} size="lg" className="size-9 rounded-xl text-xs" />
            </>
          )}
          <div className="min-w-0 flex-1">
            <div className="truncate font-bold">{opponent ?? next.name}</div>
            <div className="truncate text-xs text-muted-foreground">
              {formatMatchDay(next.starts_at, true)} · {KIND_LABEL[next.kind]}
            </div>
          </div>
        </div>
        <Button asChild shape="pill" size="sm" className="self-start">
          <Link to={`/matches/${next.match_id}`}>View match</Link>
        </Button>
      </div>
    </section>
  )
}
