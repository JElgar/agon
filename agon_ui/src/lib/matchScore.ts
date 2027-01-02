import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'

type Score = components['schemas']['Score']

/** What the query cache holds under `matchScoreQueryKey`. */
export interface ShownScore {
  /** Null when the match has no score. */
  score: Score | null
  /** The live log position the server's part of `score` goes up to. Null when
   *  that isn't known, such as for a score entered by hand. */
  seq: number | null
}

export function matchScoreQueryKey(matchId: string | undefined) {
  return ['match-score', matchId] as const
}

export async function fetchMatchScore(matchId: string): Promise<ShownScore> {
  const { data, response } = await fetchClient.GET('/matches/{match_id}/score', {
    params: { path: { match_id: matchId } },
  })
  if (response.status === 404) return { score: null, seq: 0 }
  if (!data) throw new Error('Failed to load score')
  const seq = response.headers.get('x-live-seq')
  return { score: data, seq: seq === null ? null : Number(seq) }
}
