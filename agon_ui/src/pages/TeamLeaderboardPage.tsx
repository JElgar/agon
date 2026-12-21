import { useParams, useSearchParams } from 'react-router-dom'
import { LeaderboardTable, type LeaderboardView } from '@/components/agon/team/LeaderboardTable'
import { SportPills } from '@/components/agon/team/SportPills'
import { FilterSelect, SubpageHeader } from '@/components/agon/team/TeamUi'
import { useTeamContext } from '@/hooks/useTeamContext'
import { cn } from '@/lib/utils'
import { sportLabel, type MatchType } from '@/lib/sports'
import { useTeamLeaderboard, type TeamLeaderboardScope } from '@/lib/teamLeaderboard'
import { useTeamSummary } from '@/lib/teamSummary'
import { useTeamTournaments } from '@/lib/teamTournaments'

/**
 * A team's full leaderboard (layout 2C from the Teams page design): a
 * COUNTING dropdown picks which matches count — all of them, one league
 * season, or league / cup / friendlies / squad games — and underline tabs
 * switch between Contributions (the sport's own counters) and Win rate
 * (5+ appearances). Ringers are included and tagged. Sport, scope and tab
 * live in the URL (`?sport=&counting=&view=`); `counting` is a scope name
 * or `t:<tournament id>` for one league.
 */
export function TeamLeaderboardPage() {
  const { teamId } = useParams()
  const [params, setParams] = useSearchParams()
  const { team } = useTeamContext(teamId)
  const base = useTeamSummary(teamId).data
  const sport = (params.get('sport') as MatchType | null) ?? base?.sport
  const counting = params.get('counting') ?? 'all'
  const view: LeaderboardView = params.get('view') === 'win' ? 'win' : 'contrib'
  const leagues = (useTeamTournaments(teamId).data ?? []).filter((t) => t.format === 'league')

  const tournamentId = counting.startsWith('t:') ? counting.slice(2) : undefined
  const scope = (tournamentId ? undefined : counting) as TeamLeaderboardScope | undefined
  const leaderboard = useTeamLeaderboard(teamId, { sport, scope, tournamentId })

  const set = (key: string, value: string | null) =>
    setParams(
      (prev) => {
        const next = new URLSearchParams(prev)
        if (value === null) next.delete(key)
        else next.set(key, value)
        return next
      },
      { replace: true },
    )

  const options = [
    { value: 'all', label: `All for ${team?.name ?? 'this team'}`, hint: 'Every match' },
    ...leagues.map((t) => ({ value: `t:${t.tournament_id}`, label: t.tournament_name, hint: 'League' })),
    { value: 'league', label: 'League games', hint: 'Every league' },
    { value: 'cup', label: 'Cup games' },
    { value: 'friendly', label: 'Friendlies', hint: 'vs other teams' },
    { value: 'squad', label: 'Squad games', hint: 'In-house' },
  ]

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-[18px]">
      <SubpageHeader
        backTo={`/teams/${teamId}`}
        title="Leaderboard"
        subtitle={[team?.name, sport && sportLabel(sport)].filter(Boolean).join(' · ')}
      />

      {base && base.sports.length > 1 && (
        <SportPills sports={base.sports} value={sport} onChange={(s) => set('sport', s)} />
      )}

      <FilterSelect
        label="COUNTING"
        value={counting}
        options={options}
        onChange={(v) => set('counting', v === 'all' ? null : v)}
      />

      <section className="overflow-hidden rounded-[20px] border bg-card">
        <div role="tablist" aria-label="Rank by" className="flex border-b px-2">
          {(
            [
              ['contrib', 'Contributions'],
              ['win', 'Win rate'],
            ] as const
          ).map(([k, label]) => (
            <button
              key={k}
              type="button"
              role="tab"
              aria-selected={view === k}
              onClick={() => set('view', k === 'contrib' ? null : k)}
              className={cn(
                'h-12 flex-1 text-sm font-semibold',
                view === k
                  ? 'text-foreground shadow-[inset_0_-3px_0_var(--primary)]'
                  : 'text-muted-foreground',
              )}
            >
              {label}
            </button>
          ))}
        </div>
        {leaderboard.isLoading ? (
          <div className="h-60 animate-pulse bg-muted/40" aria-hidden />
        ) : leaderboard.isError || !leaderboard.data ? (
          <p className="px-4 py-6 text-center text-sm text-muted-foreground">
            Couldn't load the leaderboard.
          </p>
        ) : (
          <LeaderboardTable leaderboard={leaderboard.data} view={view} showBars />
        )}
      </section>
    </div>
  )
}
