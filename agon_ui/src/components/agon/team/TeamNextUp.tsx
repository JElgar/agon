import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { Check } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { Avatar } from '@/components/agon/Avatar'
import { RankedBadge } from '@/components/agon/RankedBadge'
import { Button } from '@/components/ui/button'
import { useJoinMatch } from '@/hooks/useJoinMatch'
import { formatMatchDay, KIND_LABEL } from '@/lib/teamSummary'
import { DateTile } from './TeamUi'

type Team = components['schemas']['Team']
type Match = components['schemas']['Match']
type TeamNextMatch = components['schemas']['TeamNextMatch']

/**
 * A team's next match (`TeamSummary.next_match`) as a call-up card: who
 * and when, how full the team's side is, and the viewer's reply.
 *
 * The match itself (`GET /matches/{id}`) gives the side's player count and
 * cap and the viewer's state: already playing ("You're in"), able to join
 * the team's side directly (`viewer_team_join_side_ids`, one side → an
 * "I'm in" button that joins it), or otherwise a link to the match.
 * An in-house game (`kind: squad`) shows a date tile instead of crests.
 */
export function TeamNextUp({
  team,
  next,
  title = 'Next up',
}: {
  team: Team
  next: TeamNextMatch
  title?: string
}) {
  const matchQuery = useQuery({
    queryKey: ['match', next.match_id],
    retry: false,
    queryFn: async (): Promise<Match> => {
      const { data, error } = await fetchClient.GET('/matches/{match_id}', {
        params: { path: { match_id: next.match_id } },
      })
      if (error || !data) throw new Error('Failed to load match')
      return data
    },
  })
  const join = useJoinMatch(next.match_id)
  const match = matchQuery.data
  const ourSide = match?.sides.find((s) => s.team_id === team.id)
  const inHouse = next.kind === 'squad'
  const playing = !!match?.viewer_role || join.data === 'joined'
  const joinSides = match?.viewer_team_join_side_ids ?? []
  const conflict = join.data && join.data !== 'joined' ? join.data : null

  // An in-house game has two sides of this team; count the whole match.
  const count = inHouse
    ? match?.sides.reduce((n, s) => n + s.player_count, 0)
    : ourSide?.player_count
  const cap = inHouse
    ? match?.sides.every((s) => s.max_players)
      ? match.sides.reduce((n, s) => n + (s.max_players ?? 0), 0)
      : undefined
    : ourSide?.max_players

  const opponent = next.opponent?.name

  return (
    <section className="flex flex-col gap-2.5">
      <h2 className="px-1 font-display text-lg font-bold">{title}</h2>
      <div className="flex flex-col gap-3 rounded-[20px] border bg-card p-4">
        <Link to={`/matches/${next.match_id}`} className="flex items-center gap-2.5">
          {inHouse ? (
            <DateTile iso={next.starts_at} />
          ) : (
            <>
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
            </>
          )}
          <span className="min-w-0 flex-1">
            <span className="flex min-w-0 items-center gap-1.5">
              <span className="truncate font-bold">{inHouse ? next.name : (opponent ?? next.name)}</span>
              {next.ranked && <RankedBadge className="h-5 px-2 text-[10.5px]" />}
            </span>
            <span className="block truncate text-xs text-muted-foreground">
              {inHouse
                ? [KIND_LABEL[next.kind], formatMatchDay(next.starts_at, true).split(' · ')[1]]
                    .filter(Boolean)
                    .join(' · ')
                : `${formatMatchDay(next.starts_at, true)} · ${KIND_LABEL[next.kind]}`}
            </span>
          </span>
        </Link>

        {count !== undefined && (
          <div>
            <div className="mb-1.5 flex justify-between text-xs">
              <b>
                {count}
                {cap ? `/${cap}` : ''} {inHouse ? 'in' : 'confirmed'}
              </b>
              {cap !== undefined && cap > count && (
                <span className="text-muted-foreground">
                  {cap - count} {cap - count === 1 ? 'spot' : 'spots'} left
                </span>
              )}
            </div>
            {cap ? (
              <div className="h-1.5 overflow-hidden rounded-full bg-muted">
                <div
                  className="h-full bg-primary"
                  style={{ width: `${Math.min(100, (count / cap) * 100)}%` }}
                />
              </div>
            ) : null}
          </div>
        )}

        {conflict && <p className="text-xs text-destructive">{conflict.message}</p>}
        {join.isError && <p className="text-xs text-destructive">Couldn't join. Try again.</p>}

        {playing ? (
          <span className="flex items-center gap-1.5 self-start text-sm font-bold text-success">
            <Check className="size-4" />
            You're in
          </span>
        ) : joinSides.length === 1 ? (
          <Button
            shape="pill"
            size="sm"
            className="self-start"
            disabled={join.isPending}
            onClick={() => join.mutate({ side_id: joinSides[0] })}
          >
            {join.isPending ? 'Joining…' : "I'm in"}
          </Button>
        ) : (
          <Button asChild shape="pill" size="sm" variant="outline" className="self-start">
            <Link to={`/matches/${next.match_id}`}>View match</Link>
          </Button>
        )}
      </div>
    </section>
  )
}
