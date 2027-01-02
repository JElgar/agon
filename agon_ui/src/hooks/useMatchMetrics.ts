import { useQuery } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'

export type PlayerMetricsSummary = components['schemas']['PlayerMetricsSummary']
export type PlayerMetricSeries = components['schemas']['PlayerMetricSeries']
export type MetricKind = components['schemas']['MetricKind']

type SeriesOf<K extends MetricKind> = Extract<PlayerMetricSeries, { metric: K }>

/** Heart rate and distance summaries for every player whose watch recorded
 *  something in this match, keyed by user id. */
export function useMatchMetricsSummary(matchId: string | undefined) {
  return useQuery({
    queryKey: ['match-metrics-summary', matchId] as const,
    enabled: !!matchId,
    staleTime: 60_000,
    queryFn: async (): Promise<Map<string, PlayerMetricsSummary>> => {
      const { data } = await fetchClient.GET('/matches/{match_id}/metrics/summary', {
        params: { path: { match_id: matchId! } },
      })
      if (!data) throw new Error('Failed to load match metrics')
      return new Map(data.players.map((p) => [p.user_id, p]))
    },
  })
}

/** One player's readings of one metric. Only fetched while `enabled`, so an
 *  accordion row costs nothing until it is opened. */
export function usePlayerMetricSeries<K extends MetricKind>(
  matchId: string,
  userId: string,
  metric: K,
  enabled: boolean,
) {
  return useQuery({
    queryKey: ['player-metric-series', matchId, userId, metric] as const,
    enabled,
    staleTime: 60_000,
    queryFn: async (): Promise<SeriesOf<K>> => {
      const { data } = await fetchClient.GET('/matches/{match_id}/players/{user_id}/metrics', {
        params: { path: { match_id: matchId, user_id: userId }, query: { metric } },
      })
      if (!data || data.metric !== metric) throw new Error('Failed to load player metrics')
      return data as SeriesOf<K>
    },
  })
}
