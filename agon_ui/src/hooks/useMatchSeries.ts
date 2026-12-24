import { useQuery } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'

type MatchSeries = components['schemas']['MatchSeries']

/** A series' cadence hasn't finished generating occurrences while its
 *  `status` is `generating` — poll until it flips to `active`. */
export const SERIES_GENERATING_POLL_MS = 3000

export function useMatchSeries(seriesId: string | undefined) {
  return useQuery({
    queryKey: ['match-series', seriesId],
    enabled: !!seriesId,
    refetchInterval: (query) =>
      query.state.data?.status === 'generating' ? SERIES_GENERATING_POLL_MS : false,
    queryFn: async () => {
      const { data, error } = await fetchClient.GET('/match-series/{series_id}', {
        params: { path: { series_id: seriesId! } },
      })
      if (error || !data) throw new Error('Failed to load this series')
      return data
    },
  })
}

/** Whether the viewer is the series' owner or one of its admins. */
export function canManageSeries(series: MatchSeries | undefined, userId: string | undefined): boolean {
  return (
    !!series &&
    !!userId &&
    (series.created_by_user_id === userId || series.admin_user_ids.includes(userId))
  )
}
