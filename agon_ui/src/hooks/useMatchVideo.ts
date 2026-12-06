import { useQuery } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'

export type MatchVideo = components['schemas']['MatchVideo']

export const matchVideoQueryKey = (matchId: string | undefined) => ['match-video', matchId] as const

/**
 * The match's YouTube video, or `null` when it has none. While YouTube is
 * still processing it the server re-checks on each request, so this polls
 * until the video is ready or has failed.
 */
export function useMatchVideo(matchId: string | undefined) {
  return useQuery({
    queryKey: matchVideoQueryKey(matchId),
    enabled: !!matchId,
    refetchInterval: (query) => (query.state.data?.status === 'processing' ? 15_000 : false),
    queryFn: async (): Promise<MatchVideo | null> => {
      const { data, response } = await fetchClient.GET('/matches/{match_id}/video', {
        params: { path: { match_id: matchId! } },
      })
      if (response.status === 404) return null
      if (!data) throw new Error('Failed to load video')
      return data
    },
  })
}
