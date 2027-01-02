import { useInfiniteQuery } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { TeamCard } from '@/components/agon/TeamCard'
import { Button } from '@/components/ui/button'

type TeamPage = components['schemas']['TeamPage']

/** Rows shown before "Load more". */
const PAGE_SIZE = 5

/**
 * The teams the viewer follows (`GET /users/me/followed-teams`), as compact
 * rows with "Load more". Renders nothing until the viewer follows a team,
 * or if the list fails to load (a secondary section).
 */
export function FollowedTeams() {
  const list = useInfiniteQuery({
    queryKey: ['followed-teams'],
    initialPageParam: undefined as string | undefined,
    retry: false,
    queryFn: async ({ pageParam }): Promise<TeamPage> => {
      const { data, error } = await fetchClient.GET('/users/me/followed-teams', {
        params: { query: { cursor: pageParam, limit: PAGE_SIZE } },
      })
      if (error || !data) throw new Error('Failed to load followed teams')
      return data
    },
    getNextPageParam: (lastPage) => lastPage.next_cursor ?? undefined,
  })

  const items = (list.data?.pages ?? []).flatMap((page) => page.items)
  if (items.length === 0) return null

  return (
    <section className="flex flex-col gap-2.5">
      <h2 className="px-1 font-display text-lg font-bold">Following</h2>
      {/* One divided list on mobile; standalone cards in a grid from `md:`
          up — the same layout `TeamCard` is styled for. */}
      <div className="flex flex-col divide-y overflow-hidden rounded-[20px] border bg-card md:grid md:grid-cols-2 md:gap-4 md:divide-y-0 md:overflow-visible md:rounded-none md:border-0 md:bg-transparent lg:grid-cols-3">
        {items.map((team) => (
          <TeamCard key={team.id} team={team} />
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
    </section>
  )
}
