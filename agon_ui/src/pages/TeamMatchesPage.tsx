import { useParams, useSearchParams } from 'react-router-dom'
import type { components } from '@/types/api'
import { TeamRecordCard } from '@/components/agon/team/TeamRecordCard'
import {
  FilterSelect,
  ResultRow,
  RowCard,
  Section,
  SubpageHeader,
  UpcomingRow,
} from '@/components/agon/team/TeamUi'
import { SportPills } from '@/components/agon/team/SportPills'
import { SquadGamesTotals } from '@/components/agon/team/SquadGamesTotals'
import { useTeamContext } from '@/hooks/useTeamContext'
import type { MatchType } from '@/lib/sports'
import { byMonth, teamMatchView, useTeamMatches } from '@/lib/teamMatches'
import { useTeamSummary, type TeamMatchKind } from '@/lib/teamSummary'

type TeamSummary = components['schemas']['TeamSummary']
type Showing = 'all' | 'league' | 'cup' | 'friendly' | 'squad'

const SHOWING_LABEL: Record<Showing, string> = {
  all: 'All matches',
  league: 'League',
  cup: 'Cup',
  friendly: 'Friendlies',
  squad: 'Squad games',
}

/**
 * A team's matches ("See all N matches" on the team page): sport pills, a
 * SHOWING filter (All / League / Cup / Friendlies / Squad games), the
 * record for that filter — games, goals and goals per game for squad
 * games, which have no team result — then upcoming matches and results by
 * month. The sport and filter live in the URL (`?sport=&showing=`).
 */
export function TeamMatchesPage() {
  const { teamId } = useParams()
  const [params, setParams] = useSearchParams()
  const { team } = useTeamContext(teamId)
  const base = useTeamSummary(teamId).data
  const sport = (params.get('sport') as MatchType | null) ?? base?.sport
  const showing = (params.get('showing') as Showing | null) ?? 'all'
  const summary = useTeamSummary(teamId, sport).data
  const kind: TeamMatchKind | undefined = showing === 'all' ? undefined : showing
  const { upcoming, played } = useTeamMatches(teamId, { sport, kind })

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

  const counts: Record<Showing, number> | undefined = summary && {
    all: summary.record.played + summary.squad.games,
    league: summary.league.played,
    cup: summary.cup.played,
    friendly: summary.friendly.played,
    squad: summary.squad.games,
  }
  const upcomingViews = (upcoming.data ?? []).map((m) => teamMatchView(m, teamId!))
  const playedViews = (played.data ?? []).map((m) => teamMatchView(m, teamId!))

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-[18px]">
      <SubpageHeader backTo={`/teams/${teamId}`} title={team?.name ?? 'Matches'} />

      {base && base.sports.length > 1 && (
        <SportPills sports={base.sports} value={sport} onChange={(s) => set('sport', s)} />
      )}

      <FilterSelect<Showing>
        label="SHOWING"
        value={showing}
        onChange={(v) => set('showing', v === 'all' ? null : v)}
        options={(Object.keys(SHOWING_LABEL) as Showing[]).map((k) => ({
          value: k,
          label: SHOWING_LABEL[k],
          hint: counts?.[k],
        }))}
      />

      {summary && <ShowingRecord summary={summary} showing={showing} />}

      {upcomingViews.length > 0 && (
        <Section title="Upcoming">
          <RowCard>
            {upcomingViews.map((v) => (
              <UpcomingRow key={v.match.id} view={v} showKind={showing === 'all'} />
            ))}
          </RowCard>
        </Section>
      )}

      <Section title="Results">
        {played.isLoading ? (
          <div className="h-40 animate-pulse rounded-[20px] bg-card" aria-hidden />
        ) : playedViews.length === 0 ? (
          <RowCard>
            <p className="px-4 py-6 text-center text-sm text-muted-foreground">
              No results yet.
            </p>
          </RowCard>
        ) : (
          byMonth(playedViews).map((group) => (
            <div key={group.label} className="flex flex-col gap-2">
              <div className="px-1 text-[11px] font-bold tracking-wider text-muted-foreground">
                {group.label}
              </div>
              <RowCard>
                {group.views.map((v) => (
                  <ResultRow key={v.match.id} view={v} showKind={showing === 'all'} />
                ))}
              </RowCard>
            </div>
          ))
        )}
      </Section>
    </div>
  )
}

/** The record card for the SHOWING filter; squad games get their own totals. */
function ShowingRecord({ summary, showing }: { summary: TeamSummary; showing: Showing }) {
  if (showing === 'squad') return <SquadGamesTotals summary={summary} />
  const record = showing === 'all' ? summary.record : summary[showing]
  return (
    <TeamRecordCard
      record={record}
      sport={summary.sport}
      scope={showing === 'all' ? 'League · Cup · Friendlies' : ''}
      showEmpty
    />
  )
}
