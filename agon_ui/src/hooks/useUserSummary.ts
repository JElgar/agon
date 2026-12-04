import { useQuery, type UseQueryResult } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { MatchType } from '@/lib/sports'
import type { UserSummary } from '@/lib/stats'

/**
 * A player's record, counters and personal bests from `GET /users/{id}/summary`.
 * Pass a `sport` for that sport's own counters and bests; leave it out for the
 * all-sports totals and the per-sport breakdown. Stays disabled until the
 * user id is known.
 */
export function useUserSummary(
  userId: string | undefined,
  sport?: MatchType,
): UseQueryResult<UserSummary> {
  return useQuery({
    queryKey: ['user-summary', userId, sport ?? 'all'],
    enabled: !!userId,
    // `DesktopNav` reads the signed-in user's summary on every page, so without
    // this the profile/feed page mounting just after it refetches the same data.
    staleTime: 60_000,
    queryFn: async (): Promise<UserSummary> => {
      const { data, error } = await fetchClient.GET('/users/{user_id}/summary', {
        params: { path: { user_id: userId! }, query: { sport } },
      })
      if (error || !data) throw new Error('Failed to load stats')
      return data
    },
  })
}
