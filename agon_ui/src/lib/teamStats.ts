import type { components } from '@/types/api'
import type { MatchType } from '@/lib/sports'

type SportMatchStats = components['schemas']['SportMatchStats']

/**
 * The one counter a leaderboard row shows next to appearances, in its
 * sport's own terms: goals for football and netball, runs for cricket.
 * `null` for a sport with no counters yet (tennis, squash, …) or a player
 * with none.
 */
export function headlineStat(
  sport: MatchType,
  stats: SportMatchStats | undefined,
): { label: string; value: number } | null {
  if (!stats) return null
  switch (sport) {
    case 'football':
      return stats.football ? { label: 'Goals', value: stats.football.goals ?? 0 } : null
    case 'netball':
      return stats.netball ? { label: 'Goals', value: stats.netball.goals ?? 0 } : null
    case 'cricket':
      return stats.cricket ? { label: 'Runs', value: stats.cricket.runs ?? 0 } : null
    default:
      return null
  }
}
