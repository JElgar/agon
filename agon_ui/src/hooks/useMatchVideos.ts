import { useQuery } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'

export type MatchVideo = components['schemas']['MatchVideo']

export const matchVideosQueryKey = (matchId: string | undefined) => ['match-videos', matchId] as const

/**
 * The match's videos, oldest first. While YouTube is still processing any of
 * them the server re-checks on each request, so this polls until none are.
 */
export function useMatchVideos(matchId: string | undefined) {
  return useQuery({
    queryKey: matchVideosQueryKey(matchId),
    enabled: !!matchId,
    refetchInterval: (query) => (query.state.data?.some((v) => v.status === 'processing') ? 15_000 : false),
    queryFn: async (): Promise<MatchVideo[]> => {
      const { data } = await fetchClient.GET('/matches/{match_id}/videos', {
        params: { path: { match_id: matchId! } },
      })
      if (!data) throw new Error('Failed to load videos')
      return data
    },
  })
}
