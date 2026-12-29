import { useEffect } from 'react'
import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { MatchCard } from '@/components/agon/MatchCard'
import { TournamentFeedCard } from '@/components/agon/TournamentFeedCard'
import { StatBanner } from '@/components/agon/StatBanner'
import { UpcomingMatchCard } from '@/components/agon/UpcomingMatchCard'
import { Button } from '@/components/ui/button'
import { useNavigate } from 'react-router-dom'
import { useUserSummary } from '@/hooks/useUserSummary'
import { useCurrentUserId } from '@/hooks/useCurrentUserId'
import { currentUserQuery } from '@/hooks/useCurrentUser'
import { useIsDesktop } from '@/hooks/use-mobile'
import { dayLabel } from '@/lib/datetime'
import {
  usePendingMatches,
  prunePendingMatches,
} from '@/hooks/usePendingMatches'

type FeedPageData = components['schemas']['FeedPage']
type FeedMatch = components['schemas']['FeedMatch']
type FeedTournament = components['schemas']['FeedTournament']
type Match = components['schemas']['Match']
/** A server feed item (`FeedMatch`) or a viewer's own just-created `Match`,
 *  shown in the pending overlay until the async fan-out lands it in
 *  `GET /feed` (see `usePendingMatches`). `MatchCard` renders either. */
type FeedCardItem = FeedMatch | Match

/** One tile in the feed list: a match, or a tournament standing in for its
 *  matches on its first day. `starts_at` is its place in the day grouping. */
type FeedEntry =
  | { kind: 'match'; item: FeedCardItem; starts_at: string }
  | { kind: 'tournament'; item: FeedTournament; starts_at: string }

/** How far ahead a tournament that hasn't started shows in the feed. */
const TOURNAMENT_LOOKAHEAD_MS = 7 * 24 * 60 * 60 * 1000

/** Page size for the feed. The API caps at 50; 20 matches its default. */
const PAGE_SIZE = 20

/**
 * The feed: the viewer's fanned-out matches, newest first, with cursor-based
 * infinite scroll. Reads `GET /feed` via the authenticated fetch client, so it
 * relies on a signed-in session (the app shell only mounts this once auth +
 * profile gates pass).
 */
export function FeedPage() {
  const navigate = useNavigate()
  const currentUserId = useCurrentUserId()
  const queryClient = useQueryClient()
  // At the `xl` desktop breakpoint the feed restructures into two columns
  // (see `DesktopHome.dc.html`) rather than just restyling, so this needs a
  // JS breakpoint check, not CSS alone.
  const isDesktop = useIsDesktop()

  // Same cache entry and network request as `useCurrentUserId` (called
  // above) rather than a second fetch — `select` takes the half this page
  // wants. No `staleTime`, unlike that hook: the banner's season stats move
  // every time the viewer logs a match, so this reader wants them refetched
  // on mount.
  const profileQuery = useQuery({
    ...currentUserQuery,
    select: (user) => user?.profile ?? null,
  })

  const summaryQuery = useUserSummary(profileQuery.data?.id)

  const query = useInfiniteQuery({
    queryKey: ['feed'],
    initialPageParam: undefined as string | undefined,
    queryFn: async ({ pageParam }): Promise<FeedPageData> => {
      const { data, error } = await fetchClient.GET('/feed', {
        params: {
          query: { cursor: pageParam, limit: PAGE_SIZE },
        },
      })
      if (error || !data) throw new Error('Failed to load feed')
      return data
    },
    getNextPageParam: (lastPage) => lastPage.next_cursor,
  })

  // Matches the viewer just created, shown on top of the fetched feed until the
  // async fan-out lands them in `GET /feed` (see usePendingMatches).
  const pending = usePendingMatches()
  const feedItems = (query.data?.pages ?? []).flatMap((page) => page.items)
  const serverItems = feedItems.filter(
    (item): item is Extract<typeof item, { type: 'Match' }> => item.type === 'Match',
  )

  // Once the server feed contains a pending match, drop it from the overlay so
  // it isn't rendered twice. Done in an effect — it mutates the query cache.
  const serverIdsKey = serverItems.map((i) => i.id).join(',')
  useEffect(() => {
    if (pending.length === 0) return
    const serverIds = new Set(serverItems.map((i) => i.id))
    prunePendingMatches(queryClient, serverIds)
    // serverIdsKey captures the set of ids; re-run only when it changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [serverIdsKey, pending.length, queryClient])

  // The stats banner only needs the profile to have loaded; it doesn't block
  // on (or get blocked by) the feed query below.
  const banner = profileQuery.data && summaryQuery.data && (
    <StatBanner
      name={profileQuery.data.name}
      profileImageUrl={profileQuery.data.profile_image?.image_url}
      summary={summaryQuery.data}
    />
  )

  // "Coming up" is the viewer's OWN business with a match — going, invited,
  // or able to self-join via a team — not every scheduled match from people/
  // teams they follow. `viewer_is_going`/`viewer_invitation_pending`/
  // `viewer_can_join_side_ids` are all resolved server-side at fan-out time
  // (see `FeedMatch`'s doc comments); this is NOT the same as
  // `viewer_side_id != null`, which misses an unassigned-but-going
  // participant entirely. Soonest first, a horizontal strip above the
  // day-grouped activity below. Naturally empty (and hidden) until the feed
  // query resolves, same as `banner` above. A match stays `scheduled` even
  // once its kickoff has passed (until someone scores or cancels it), so
  // this strip would otherwise fill up with stale games nobody ever played —
  // drop anything more than 24h past `starts_at`.
  const upcomingCutoff = Date.now() - 24 * 60 * 60 * 1000
  const upcoming = [...serverItems]
    .filter(
      (m) =>
        m.status === 'scheduled' &&
        (m.viewer_is_going ||
          m.viewer_invitation_pending ||
          m.viewer_can_join_side_ids.length > 0) &&
        new Date(m.starts_at).getTime() >= upcomingCutoff,
    )
    .sort(
      (a, b) =>
        comingUpRank(a) - comingUpRank(b) ||
        new Date(a.starts_at).getTime() - new Date(b.starts_at).getTime(),
    )

  const comingUp = upcoming.length > 0 && (
    <div className="flex flex-col gap-3">
      <div className="flex items-center justify-between px-1">
        <h2 className="font-display text-lg font-bold">
          Coming up{' '}
          <span className="text-base font-semibold text-muted-foreground">
            {upcoming.length}
          </span>
        </h2>
        <Button
          variant="ghost"
          size="sm"
          className="h-auto p-0 text-sm font-semibold text-primary hover:bg-transparent"
          onClick={() => navigate('/matches')}
        >
          See all ›
        </Button>
      </div>
      {/* A horizontal snap-scroll strip below `xl`; a plain vertical stack
          in the desktop sidebar, where there's no room to scroll sideways
          (see `DesktopHome.dc.html`). `UpcomingMatchCard` itself switches
          from a fixed 300px card to full-width at the same breakpoint. */}
      <div
        aria-label="Upcoming matches"
        className="-mx-4 flex snap-x snap-mandatory gap-2.5 overflow-x-auto scroll-pl-4 px-4 pb-1 xl:mx-0 xl:flex-col xl:overflow-visible xl:px-0 xl:pb-0"
        style={{ scrollbarWidth: 'none' }}
      >
        {upcoming.map((m) => (
          <UpcomingMatchCard
            key={m.id}
            match={m}
            onOpen={() => navigate(`/matches/${m.id}`)}
            fullWidth={upcoming.length === 1}
          />
        ))}
      </div>
    </div>
  )

  if (query.isLoading) {
    return (
      <div className="mx-auto flex max-w-xl flex-col gap-6">
        {banner}
        <FeedSkeleton />
      </div>
    )
  }

  if (query.isError) {
    return (
      <div className="mx-auto flex max-w-xl flex-col gap-6">
        {banner}
        <div className="py-16 text-center">
          <p className="mb-4 text-muted-foreground">Couldn't load your feed.</p>
          <Button variant="outline" onClick={() => query.refetch()}>
            Retry
          </Button>
        </div>
      </div>
    )
  }

  // Merge the pending overlay ahead of the server feed, deduped by id (a match
  // that's in both — mid-reconciliation — renders once, from the server copy).
  const serverIds = new Set(serverItems.map((i) => i.id))
  const pendingItems: Match[] = pending.filter((m) => !serverIds.has(m.id))
  const entries: FeedEntry[] = [
    ...pendingItems.map((item): FeedEntry => ({ kind: 'match', item, starts_at: item.starts_at })),
    ...feedItems.map((item): FeedEntry =>
      item.type === 'Match'
        ? { kind: 'match', item, starts_at: item.starts_at }
        : {
            kind: 'tournament',
            item,
            starts_at: item.tournament.first_round_starts_at,
          },
    ),
  ]

  // The day-grouped feed itself only shows games "scheduled soon" — a
  // scheduled match starting more than 24h from now belongs in "Coming up"/
  // "See all scheduled games" instead, not the main activity list (in_progress
  // and completed matches are unaffected).
  const feedSoonCutoff = Date.now() + 24 * 60 * 60 * 1000
  const tournamentCutoff = Date.now() + TOURNAMENT_LOOKAHEAD_MS
  const items = entries.filter((entry) =>
    entry.kind === 'tournament'
      ? entry.item.tournament.status !== 'open' ||
        new Date(entry.starts_at).getTime() <= tournamentCutoff
      : entry.item.status !== 'scheduled' ||
        new Date(entry.starts_at).getTime() <= feedSoonCutoff,
  )

  if (items.length === 0) {
    return (
      <div className="mx-auto flex max-w-xl flex-col gap-6">
        {banner}
        {comingUp}
        <div className="py-16 text-center">
          <h2 className="mb-1 text-lg font-medium">Your feed is empty</h2>
          <p className="mb-4 text-sm text-muted-foreground">
            Matches you play and the people you follow show up here.
          </p>
          <Button onClick={() => navigate('/matches/new')}>Log a match</Button>
        </div>
      </div>
    )
  }

  const renderCard = (entry: FeedEntry) =>
    entry.kind === 'tournament' ? (
      <TournamentFeedCard
        key={`tournament-${entry.item.id}`}
        tile={entry.item}
        onOpen={() => navigate(`/tournaments/${entry.item.id}`)}
      />
    ) : (
      <MatchCard
        key={entry.item.id}
        match={entry.item}
        currentUserId={currentUserId}
        onOpen={() => navigate(`/matches/${entry.item.id}`)}
      />
    )

  const loadMore = query.hasNextPage && (
    <Button
      variant="outline"
      className="mt-2"
      disabled={query.isFetchingNextPage}
      onClick={() => query.fetchNextPage()}
    >
      {query.isFetchingNextPage ? 'Loading…' : 'Load more'}
    </Button>
  )

  // Below `xl`, everything (live or not) is grouped by day, as one list —
  // matches `Main.dc.html`/`TabletHome.dc.html`. At `xl`, `DesktopHome.dc.html`
  // pulls live matches into their own "Live now" section above the day
  // groups instead, since the two-column layout has room for it.
  if (isDesktop) {
    const isLive = (entry: FeedEntry) => entry.kind === 'match' && entry.item.status === 'in_progress'
    const liveItems = items.filter(isLive)
    const otherItems = items.filter((entry) => !isLive(entry))
    const sections = groupByDay(otherItems)

    return (
      <div className="mx-auto flex max-w-[980px] items-start justify-center gap-10">
        <main className="flex w-[600px] shrink-0 flex-col gap-3">
          <h1 className="font-display text-2xl font-extrabold">Home</h1>
          {liveItems.length > 0 && (
            <div className="flex flex-col gap-3">
              <h2 className="px-1 font-display text-lg font-bold">Live now</h2>
              {liveItems.map(renderCard)}
            </div>
          )}
          {sections.map((section) => (
            <div key={section.label} className="flex flex-col gap-3">
              <h2 className="px-1 font-display text-lg font-bold">{section.label}</h2>
              {section.items.map(renderCard)}
            </div>
          ))}
          {loadMore}
        </main>
        <aside className="flex w-[340px] shrink-0 flex-col gap-3">
          {banner}
          {comingUp}
        </aside>
      </div>
    )
  }

  const sections = groupByDay(items)

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-6">
      {banner}
      {comingUp}

      {sections.map((section) => (
        <div key={section.label} className="flex flex-col gap-3">
          <h2 className="px-1 font-display text-lg font-bold">{section.label}</h2>
          {section.items.map(renderCard)}
        </div>
      ))}

      {loadMore}
    </div>
  )
}

/**
 * Bucket feed items into day-labelled sections ("Today", "Yesterday", …),
 * preserving the feed's existing newest-first order — items already arrive
 * sorted by `starts_at`, so this only needs to notice when the label changes,
 * not re-sort anything.
 */
function groupByDay(
  items: FeedEntry[],
): { label: string; items: FeedEntry[] }[] {
  const sections: { label: string; items: FeedEntry[] }[] = []
  for (const item of items) {
    const label = dayLabel(item.starts_at)
    const last = sections[sections.length - 1]
    if (last && last.label === label) {
      last.items.push(item)
    } else {
      sections.push({ label, items: [item] })
    }
  }
  return sections
}

/** Placeholder cards while the first page loads. */
function FeedSkeleton() {
  return (
    <div className="mx-auto flex max-w-xl flex-col gap-3">
      {Array.from({ length: 3 }).map((_, i) => (
        <div
          key={i}
          className="h-48 animate-pulse rounded-xl border bg-card"
          aria-hidden
        />
      ))}
    </div>
  )
}

/**
 * "Coming up" order: invitations the viewer hasn't answered first, then
 * games they could join, then ones they're going to (soonest first within
 * each).
 */
function comingUpRank(m: {
  viewer_is_going: boolean
  viewer_invitation_pending: boolean
}): number {
  if (m.viewer_invitation_pending && !m.viewer_is_going) return 0
  if (!m.viewer_is_going) return 1
  return 2
}
