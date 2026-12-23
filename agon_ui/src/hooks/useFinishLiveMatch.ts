import { useMutation } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { fetchClient } from '@/lib/api-client'
import { readLiveRecord, uploadQueue } from '@/lib/liveQueue'
import { matchScoreQueryKey } from '@/lib/matchScore'
import { useLiveContext } from '@/hooks/useLiveScore'
import type { components } from '@/types/api'

type Match = components['schemas']['Match']
type Score = components['schemas']['Score']
type UpdateMatchInput = components['schemas']['UpdateMatchInput']

/**
 * Finishes a live-scored match: uploads anything still queued, then sets
 * `status: completed` with the score this device shows.
 *
 * The server works out the score from its own log and answers 409 if the two
 * differ (another device recorded something since the last poll). The score on
 * screen is refreshed and the scorer taps again, rather than the app finishing
 * with a score they haven't seen.
 */
export function useFinishLiveMatch(match: Match) {
  const navigate = useNavigate()
  const ctx = useLiveContext()
  const { queryClient } = ctx
  const scoreKey = matchScoreQueryKey(match.id)

  return useMutation({
    networkMode: 'always',
    mutationFn: async () => {
      try {
        await uploadQueue(ctx, match.id)
      } catch {
        const count = readLiveRecord(ctx.account, match.id)?.events.length ?? 0
        throw new Error(
          `${count === 1 ? "1 change hasn't" : `${count} changes haven't`} been uploaded yet. You can finish the match once they have.`,
        )
      }
      if (!navigator.onLine) throw new Error("You're offline. You can finish the match once you're back online.")

      const score = queryClient.getQueryData<Score | null>(scoreKey)
      const body: UpdateMatchInput = { status: 'completed', score: score ?? undefined }
      const { error, response } = await fetchClient.PATCH('/matches/{match_id}', {
        params: { path: { match_id: match.id } },
        body,
      })
      if (response.status === 409) {
        await queryClient.refetchQueries({ queryKey: scoreKey })
        throw new Error('The live score just changed — check the updated score above, then finish again')
      }
      if (error) throw new Error('Failed to finish the match')
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['match', match.id] })
      void queryClient.invalidateQueries({ queryKey: ['feed'] })
      void queryClient.invalidateQueries({ queryKey: ['tournament'] })
      // A round of a rotating tournament goes straight on to the next one.
      navigate(
        match.tournament?.format === 'rotating'
          ? `/tournaments/${match.tournament.tournament_id}?tab=rounds&addRound=1`
          : `/matches/${match.id}`,
      )
    },
  })
}
