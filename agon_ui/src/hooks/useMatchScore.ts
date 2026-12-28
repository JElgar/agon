import { useQuery } from '@tanstack/react-query'
import { useAuth } from '@/hooks/useAuth'
import { readLiveRecord } from '@/lib/liveQueue'
import { fetchMatchScore, matchScoreQueryKey, type ShownScore } from '@/lib/matchScore'
import type { components } from '@/types/api'

type Score = components['schemas']['Score']

const selectScore = (shown: ShownScore): Score | null => shown.score

/**
 * A match's resolved sport-specific score (`Score`) — the per-innings/
 * per-player breakdown alongside the headline totals, distinct from the
 * live-scoring event log. Populated whether the match was scored live
 * (ball-by-ball) or entered as a finished result directly — it's the same
 * `Score` served here, embedded on `Match.confirmed_score`/`pending_score`,
 * and persisted as the match's live-scoring record. `null` (not `undefined`)
 * means the match has no score recorded, a normal state distinct from
 * "still loading".
 *
 * While this device has live events the server doesn't, the score includes
 * them (see `lib/liveQueue`).
 */
export function useMatchScore(
  matchId: string | undefined,
  options?: { enabled?: boolean; refetchInterval?: number | false; initialData?: ShownScore },
) {
  const { user } = useAuth()
  return useQuery({
    queryKey: matchScoreQueryKey(matchId),
    enabled: !!matchId && (options?.enabled ?? true),
    refetchInterval: options?.refetchInterval,
    initialData: options?.initialData,
    initialDataUpdatedAt: 0,
    queryFn: async (): Promise<ShownScore> => {
      const queued = () => {
        const record = readLiveRecord(user.id, matchId!)
        return record?.events.length ? { score: record.view, seq: record.baseSeq } : null
      }
      const before = queued()
      if (before) return before
      const fetched = await fetchMatchScore(matchId!)
      return queued() ?? fetched
    },
    select: selectScore,
  })
}
