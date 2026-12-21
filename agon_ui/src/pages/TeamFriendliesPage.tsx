import { useState } from 'react'
import { useParams } from 'react-router-dom'
import type { components } from '@/types/api'
import { LeaderboardTable } from '@/components/agon/team/LeaderboardTable'
import { SquadGamesTotals } from '@/components/agon/team/SquadGamesTotals'
import { TeamNextUp } from '@/components/agon/team/TeamNextUp'
import { TeamRecordCard } from '@/components/agon/team/TeamRecordCard'
import {
  FilterSelect,
  ResultRow,
  RowCard,
  Section,
  SeeAll,
  SubpageHeader,
} from '@/components/agon/team/TeamUi'
import { useTeamContext } from '@/hooks/useTeamContext'
import { teamMatchView, useTeamMatches, yearBounds } from '@/lib/teamMatches'
import { useTeamLeaderboard } from '@/lib/teamLeaderboard'
import { useTeamSummary } from '@/lib/teamSummary'

type SearchMatch = components['schemas']['SearchMatch']
type TeamNextMatch = components['schemas']['TeamNextMatch']

/** Results shown before "All N …". */
const RESULTS_PREVIEW = 6
/** Previous years offered besides this one and "All time". */
const PAST_YEARS = 2

/**
 * A team's friendlies (games vs other teams outside any league or cup) or
 * squad games (in-house, both sides this team), per the Teams page design:
 * a SHOWING period (this year by default, so stats reset each January;
 * past years; all time), the record for that period — W–D–L for
 * friendlies, games / goals / goals per game for squad games — the next
 * one, a top-3 leaderboard and recent results.
 *
 * Records come from the team summary limited to the period; the
 * leaderboard from the team leaderboard scoped to `friendly` / `squad`
 * over the same period; matches from `GET /matches?team_id=…&kind=…`.
 */
export function TeamFriendliesPage({ kind }: { kind: 'friendly' | 'squad' }) {
  const { teamId } = useParams()
  const { team } = useTeamContext(teamId)
  const thisYear = new Date().getFullYear()
  const [period, setPeriod] = useState<string>(String(thisYear))
  const range = period === 'all' ? {} : yearBounds(Number(period))

  const base = useTeamSummary(teamId).data
  const sport = base?.sport
  const summary = useTeamSummary(teamId, sport, range).data
  const leaderboard = useTeamLeaderboard(teamId, { sport, scope: kind, ...range }).data
  const { upcoming, played } = useTeamMatches(teamId, { kind, sport, ...range })

  const friendly = kind === 'friendly'
  const noun = friendly ? 'friendlies' : 'games'
  const results = (played.data ?? []).map((m) => teamMatchView(m, teamId!))
  const total = friendly ? summary?.friendly.played : summary?.squad.games
  const next = upcoming.data?.[0]

  const periods = [
    { value: String(thisYear), label: String(thisYear) },
    ...Array.from({ length: PAST_YEARS }, (_, i) => {
      const y = String(thisYear - 1 - i)
      return { value: y, label: y }
    }),
    { value: 'all', label: 'All time' },
  ]

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-[18px]">
      <SubpageHeader
        backTo={`/teams/${teamId}`}
        eyebrow={team?.name}
        title={friendly ? 'Friendlies' : 'Squad games'}
        subtitle={friendly ? 'vs other teams · outside any league or cup' : undefined}
      />

      <FilterSelect label="SHOWING" value={period} options={periods} onChange={setPeriod} />

      {summary &&
        (friendly ? (
          <TeamRecordCard
            record={summary.friendly}
            sport={summary.sport}
            scope=""
            showEmpty
          />
        ) : (
          <SquadGamesTotals summary={summary} label="" />
        ))}

      {next && team && (
        <TeamNextUp
          team={team}
          next={asNextMatch(next, kind, teamId!)}
          title={friendly ? 'Next friendly' : 'Next squad game'}
        />
      )}

      {leaderboard && leaderboard.rows.length > 0 && (
        <Section
          title="Leaderboard"
          action={
            <SeeAll to={`/teams/${teamId}/leaderboard?sport=${leaderboard.sport}&counting=${kind}`} />
          }
        >
          <div className="overflow-hidden rounded-[20px] border bg-card">
            <LeaderboardTable leaderboard={leaderboard} limit={3} />
          </div>
        </Section>
      )}

      <Section title={friendly ? 'Results' : 'Match history'}>
        {played.isLoading ? (
          <div className="h-40 animate-pulse rounded-[20px] bg-card" aria-hidden />
        ) : results.length === 0 ? (
          <RowCard>
            <p className="px-4 py-6 text-center text-sm text-muted-foreground">
              No {noun} in this period.
            </p>
          </RowCard>
        ) : (
          <RowCard>
            {results.slice(0, RESULTS_PREVIEW).map((v) => (
              <ResultRow key={v.match.id} view={v} showKind={false} />
            ))}
            {(total ?? results.length) > RESULTS_PREVIEW && (
              <SeeAll to={`/teams/${teamId}/matches?showing=${kind}`}>
                <span className="block px-4 py-3 text-center">
                  All {total ?? results.length} {noun} ›
                </span>
              </SeeAll>
            )}
          </RowCard>
        )}
      </Section>
    </div>
  )
}

/** A listed match in `TeamNextUp`'s shape. */
function asNextMatch(m: SearchMatch, kind: 'friendly' | 'squad', teamId: string): TeamNextMatch {
  const opp = m.sides.find((s) => s.team_id !== teamId)
  return {
    match_id: m.id,
    name: m.name,
    kind,
    ranked: m.ranked,
    starts_at: m.starts_at,
    opponent: opp ? { team_id: opp.team_id, name: opp.team_name ?? opp.name } : undefined,
  }
}
