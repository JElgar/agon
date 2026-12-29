export function matchScoreQueryKey(matchId: string | undefined) {
  return ['match-score', matchId] as const
}
