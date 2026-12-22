import { useParams, useSearchParams } from 'react-router-dom'
import { SortableLeaderboard } from '@/components/agon/team/SortableLeaderboard'
import { SportPills } from '@/components/agon/team/SportPills'
import { FilterSelect, SubpageHeader } from '@/components/agon/team/TeamUi'
import { useTeamContext } from '@/hooks/useTeamContext'
import { sportLabel, type MatchType } from '@/lib/sports'
import { useTeamLeaderboard, type TeamLeaderboardScope } from '@/lib/teamLeaderboard'
import { useTeamSummary } from '@/lib/teamSummary'
import { useTeamTournaments } from '@/lib/teamTournaments'

/**
 * A team's full leaderboard: a COUNTING dropdown picks which matches count
 * (all of them, one league season, or league / cup / friendlies / squad
 * games), then one table with the sport's counters, Apps and Win%, sorted
 * by tapping a column header (`SortableLeaderboard`). Ringers are included
 * and tagged. Sport and scope live in the URL (`?sport=&counting=`);
 * `counting` is a scope name or `t:<tournament id>` for one league.
 */
export function TeamLeaderboardPage() {
  const { teamId } = useParams()
  const [params, setParams] = useSearchParams()
  const { team } = useTeamContext(teamId)
  const base = useTeamSummary(teamId).data
  const sport = (params.get('sport') as MatchType | null) ?? base?.sport
  const counting = params.get('counting') ?? 'all'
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
        {leaderboard.isLoading ? (
          <div className="h-60 animate-pulse bg-muted/40" aria-hidden />
        ) : leaderboard.isError || !leaderboard.data ? (
          <p className="px-4 py-6 text-center text-sm text-muted-foreground">
            Couldn't load the leaderboard.
          </p>
        ) : (
          <SortableLeaderboard leaderboard={leaderboard.data} />
        )}
      </section>
    </div>
  )
}
