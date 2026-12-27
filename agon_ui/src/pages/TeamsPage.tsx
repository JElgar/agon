import { useInfiniteQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { Plus, Search, Users } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { FollowedTeams } from '@/components/agon/team/FollowedTeams'
import { TeamInvitations } from '@/components/agon/team/TeamInvitations'
import { TeamOverviewCard } from '@/components/agon/team/TeamOverviewCard'
import { Card } from '@/components/ui/card'
import { Button } from '@/components/ui/button'

type TeamPage = components['schemas']['TeamPage']

/** Page size for the list. The API caps at 50; 20 matches its default. */
const PAGE_SIZE = 20

/**
 * The Teams tab: pending team invitations, "Your teams" (`GET
 * /users/me/teams`, cursor-paginated) as cards with each team's sports, form
 * and next match, then the teams the viewer follows. Plus the entry point
 * for creating a team. Reached from the sidebar (desktop) and the profile
 * page's Account section (mobile) — see `AppSidebar` / `ProfilePage`.
 */
export function TeamsPage() {
  const list = useInfiniteQuery({
    queryKey: ['my-teams'],
    initialPageParam: undefined as string | undefined,
    queryFn: async ({ pageParam }): Promise<TeamPage> => {
      const { data, error } = await fetchClient.GET('/users/me/teams', {
        params: { query: { cursor: pageParam, limit: PAGE_SIZE } },
      })
      if (error || !data) throw new Error('Failed to load teams')
      return data
    },
    getNextPageParam: (lastPage) => lastPage.next_cursor ?? undefined,
  })

  const items = (list.data?.pages ?? []).flatMap((page) => page.items)

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-[18px] md:max-w-3xl md:gap-6 lg:max-w-5xl">
      <div className="flex items-center justify-between gap-2">
        <h1 className="font-display text-2xl font-extrabold md:text-3xl">Teams</h1>
        <div className="flex items-center gap-2">
          <Button
            asChild
            variant="outline"
            size="icon"
            className="size-11 rounded-full bg-card"
            aria-label="Find a team"
          >
            <Link to="/teams/find">
              <Search className="size-5" />
            </Link>
          </Button>
          <Button asChild shape="pill" className="h-11 gap-1.5 px-4">
            <Link to="/teams/new">
              <Plus className="size-4" />
              Create
            </Link>
          </Button>
        </div>
      </div>

      <TeamInvitations />

      <section className="flex flex-col gap-2.5">
        <h2 className="px-1 font-display text-lg font-bold">Your teams</h2>
        <ListBody list={list} items={items} />
      </section>

      <FollowedTeams />
    </div>
  )
}

interface ListBodyProps {
  list: ReturnType<typeof useInfiniteQuery<TeamPage>>
  items: components['schemas']['TeamListItem'][]
}

/** The list region: loading / error / empty / list states, plus "Load more". */
function ListBody({ list, items }: ListBodyProps) {
  if (list.isLoading) {
    return (
      <div className="flex flex-col gap-2.5 md:grid md:grid-cols-2 md:gap-4 lg:grid-cols-3">
        {Array.from({ length: 3 }).map((_, i) => (
          <div key={i} className="flex items-center gap-3 rounded-[20px] border bg-card p-4">
            <div className="size-[52px] shrink-0 animate-pulse rounded-2xl bg-muted" />
            <div className="flex-1 space-y-2">
              <div className="h-3.5 w-1/3 animate-pulse rounded bg-muted" />
              <div className="h-3 w-1/2 animate-pulse rounded bg-muted" />
            </div>
          </div>
        ))}
      </div>
    )
  }

  if (list.isError) {
    return (
      <div className="py-12 text-center">
        <p className="mb-3 text-sm text-muted-foreground">Couldn't load your teams.</p>
        <Button variant="outline" shape="pill" size="sm" onClick={() => list.refetch()}>
          Retry
        </Button>
      </div>
    )
  }

  if (items.length === 0) {
    return (
      <Card className="flex flex-col items-center gap-2 py-16 text-center">
        <Users className="size-8 text-muted-foreground" />
        <p className="text-sm text-muted-foreground">
          You're not on a team yet.
        </p>
      </Card>
    )
  }

  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex flex-col gap-2.5 md:grid md:grid-cols-2 md:gap-4 lg:grid-cols-3">
        {items.map((team) => (
          <TeamOverviewCard key={team.id} team={team} />
        ))}
      </div>

      {list.hasNextPage && (
        <Button
          variant="outline"
          shape="pill"
          className="h-11 md:mx-auto md:w-auto md:px-10"
          disabled={list.isFetchingNextPage}
          onClick={() => list.fetchNextPage()}
        >
          {list.isFetchingNextPage ? 'Loading…' : 'Load more'}
        </Button>
      )}
    </div>
  )
}
