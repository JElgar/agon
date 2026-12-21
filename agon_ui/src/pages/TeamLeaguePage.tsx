import { useQueries, useQuery } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from 'react-router-dom'
import { format } from 'date-fns'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { Avatar } from '@/components/agon/Avatar'
import { TeamTopPerformers } from '@/components/agon/team/TeamTopPerformers'
import { FilterSelect, RowCard, Section, SeeAll, SubpageHeader } from '@/components/agon/team/TeamUi'
import { useTeamContext } from '@/hooks/useTeamContext'
import { cn } from '@/lib/utils'
import { leagueForm, leagueTable, positionByMatchday } from '@/lib/leagueTable'
import { listAllTournamentMatches } from '@/lib/tournaments'
import { useTeamLeaderboard } from '@/lib/teamLeaderboard'
import { OUTCOME_LETTER } from '@/lib/teamSummary'
import {
  ordinalSuffix,
  standingOf,
  standingsQuery,
  TOURNAMENT_STATUS_LABEL,
  useTeamTournaments,
} from '@/lib/teamTournaments'

type Tournament = components['schemas']['Tournament']

/**
 * A team in one league (reached from its Competitions card): the team's
 * position, points and record in the league, its position after each
 * matchday, the table with its row highlighted, its top players in this
 * league only, and its remaining fixtures. A SEASON picker switches
 * between the leagues the team has played in.
 *
 * The table order and points are the league's standings (`GET
 * /tournaments/{id}/standings`); names, goal difference, form and the
 * matchday chart are worked out from the league's matches (`GET
 * /tournaments/{id}/matches`) with the league's points rules.
 */
export function TeamLeaguePage() {
  const { teamId, tournamentId } = useParams()
  const navigate = useNavigate()
  const { team } = useTeamContext(teamId)
  const leagues = (useTeamTournaments(teamId).data ?? []).filter((t) => t.format === 'league')
  const leagueStandings = useQueries({
    queries: leagues.map((t) => standingsQuery(t.tournament_id)),
  })

  const tournamentQuery = useQuery({
    queryKey: ['tournament', tournamentId],
    enabled: !!tournamentId,
    queryFn: async (): Promise<Tournament> => {
      const { data, error } = await fetchClient.GET('/tournaments/{tournament_id}', {
        params: { path: { tournament_id: tournamentId! } },
      })
      if (error || !data) throw new Error('Failed to load league')
      return data
    },
  })
  const matchesQuery = useQuery({
    queryKey: ['tournament-matches-all', tournamentId],
    enabled: !!tournamentId,
    queryFn: () => listAllTournamentMatches(tournamentId!),
  })
  const standings = useQuery({ ...standingsQuery(tournamentId!), enabled: !!tournamentId })
  const leaderboard = useTeamLeaderboard(teamId, {
    sport: tournamentQuery.data?.match_type,
    tournamentId,
  }).data

  const tournament = tournamentQuery.data
  const matches = matchesQuery.data ?? []
  const rows = standings.data?.rows ?? []
  const ours = standingOf(rows, teamId!)
  const table = tournament ? leagueTable(tournament, matches) : []
  const tableById = new Map(table.map((r) => [r.teamId, r]))
  const mine = tableById.get(teamId!)
  const positions = tournament ? positionByMatchday(tournament, matches, teamId!) : []
  const form = leagueForm(matches, teamId!).slice(0, 3)
  const remaining = matches.filter(
    (m) => m.status === 'scheduled' && m.sides.some((s) => s.team_id === teamId),
  )
  const teamCount = Math.max(rows.length, tournament?.entry_count ?? 0)

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-[18px]">
      <SubpageHeader
        backTo={`/teams/${teamId}`}
        eyebrow={team ? `${team.name} in` : undefined}
        title={tournament?.name ?? 'League'}
      />

      {leagues.length > 1 && (
        <FilterSelect
          label="SEASON"
          value={tournamentId!}
          onChange={(tid) => navigate(`/teams/${teamId}/league/${tid}`, { replace: true })}
          options={leagues.map((t, i) => {
            const st = standingOf(leagueStandings[i]?.data?.rows ?? [], teamId!)
            return {
              value: t.tournament_id,
              label: t.tournament_name,
              hint:
                t.status === 'in_progress'
                  ? 'Live'
                  : st
                    ? `${st.position}${ordinalSuffix(st.position)}`
                    : TOURNAMENT_STATUS_LABEL[t.status],
            }
          })}
        />
      )}

      {ours && (
        <section
          aria-label="Position"
          className="flex flex-col gap-4 rounded-[20px] bg-foreground p-[18px] text-background"
        >
          <div className="flex items-end justify-between gap-3">
            <div>
              <div className="text-xs text-background/70">Position</div>
              <div className="font-display text-[40px] leading-none font-extrabold text-warning">
                {ours.position}
                <span className="text-lg">{ordinalSuffix(ours.position)}</span>
                {teamCount > 0 && (
                  <span className="text-base text-background/70"> of {teamCount}</span>
                )}
              </div>
            </div>
            <div className="text-right">
              <div className="font-display text-2xl font-extrabold">
                {ours.row.points} <span className="text-sm text-background/70">pts</span>
              </div>
              <div className="text-xs text-background/70">
                {[
                  ours.position > 1
                    ? `${ours.leader.points - ours.row.points} behind ${tableById.get(ours.leader.entrant_id)?.name ?? '1st'}`
                    : 'Top of the table',
                  remaining.length > 0 ? `${remaining.length} to play` : null,
                ]
                  .filter(Boolean)
                  .join(' · ')}
              </div>
            </div>
          </div>
          <div className="grid grid-cols-4 gap-2 border-t border-background/15 pt-3.5">
            <Stat v={ours.row.played} l="Played" />
            <Stat v={`${ours.row.won}–${ours.row.drawn}–${ours.row.lost}`} l="W–D–L" />
            <Stat
              v={mine ? signed(mine.goalsFor - mine.goalsAgainst) : '–'}
              l="Goal diff"
            />
            <Stat v={form.map((o) => OUTCOME_LETTER[o]).join('') || '–'} l="Form" />
          </div>
        </section>
      )}

      {positions.length > 1 && teamCount > 1 && (
        <Section title="Position by matchday">
          <div className="rounded-[20px] border bg-card p-4">
            <div
              role="img"
              aria-label={`League position after each matchday: ${positions.map((p) => p.position).join(', ')}`}
              className="flex h-[150px] gap-1.5"
            >
              {positions.map((p) => (
                <div key={p.round} className="flex flex-1 flex-col items-center gap-1.5">
                  <div className="relative w-full flex-1">
                    <div
                      className={cn(
                        'absolute left-1/2 flex size-7 -translate-x-1/2 items-center justify-center rounded-full font-display text-xs font-extrabold',
                        p.position <= 2
                          ? 'bg-primary text-primary-foreground'
                          : 'bg-accent text-accent-foreground',
                      )}
                      style={{ top: `calc(${((p.position - 1) / (teamCount - 1)) * 100}% - ${((p.position - 1) / (teamCount - 1)) * 28}px)` }}
                    >
                      {p.position}
                    </div>
                  </div>
                  <div className="text-[11px] text-muted-foreground">{p.round + 1}</div>
                </div>
              ))}
            </div>
            <div className="mt-2 text-center text-[11px] text-muted-foreground">
              Matchday · higher is better
            </div>
          </div>
        </Section>
      )}

      {rows.length > 0 && (
        <Section
          title="Table"
          action={<SeeAll to={`/tournaments/${tournamentId}`}>Full league ›</SeeAll>}
        >
          <div className="overflow-hidden rounded-[20px] border bg-card">
            <div className="flex items-center gap-2.5 px-4 py-2 text-[11px] font-bold tracking-wider text-muted-foreground">
              <span className="w-5">#</span>
              <span className="flex-1">TEAM</span>
              <span className="w-7 text-right">P</span>
              <span className="w-8 text-right">GD</span>
              <span className="w-9 text-right">PTS</span>
            </div>
            {rows.map((r, i) => {
              const me = r.entrant_id === teamId
              const t = tableById.get(r.entrant_id)
              const name = t?.name ?? r.display_name ?? 'Team'
              return (
                <Link
                  key={r.entrant_id}
                  to={`/teams/${r.entrant_id}`}
                  className={cn(
                    'flex items-center gap-2.5 border-t px-4 py-2.5 text-sm',
                    me && 'bg-banner-tint font-bold',
                  )}
                >
                  <span className="w-5 font-display font-extrabold">{i + 1}</span>
                  <Avatar
                    name={name}
                    size="md"
                    className={cn('size-7 rounded-lg text-[10px]', me && 'bg-primary text-primary-foreground')}
                  />
                  <span className="min-w-0 flex-1 truncate">{name}</span>
                  <span className="w-7 text-right text-muted-foreground">{r.played}</span>
                  <span className="w-8 text-right text-muted-foreground">
                    {t ? signed(t.goalsFor - t.goalsAgainst) : '–'}
                  </span>
                  <span className="w-9 text-right font-display font-extrabold">{r.points}</span>
                </Link>
              )
            })}
          </div>
        </Section>
      )}

      {leaderboard && leaderboard.rows.length > 0 && (
        <div className="flex flex-col gap-2.5">
          <TeamTopPerformers leaderboard={leaderboard} caption="This league" />
          <SeeAll to={`/teams/${teamId}/leaderboard?counting=t:${tournamentId}`}>
            Full leaderboard for this league ›
          </SeeAll>
        </div>
      )}

      {remaining.length > 0 && (
        <Section title="Remaining fixtures">
          <RowCard>
            {remaining.map((m) => {
              const opp = m.sides.find((s) => s.team_id !== teamId)
              const oppName = opp?.team_name ?? opp?.name ?? 'Opposition'
              const st = opp?.team_id ? standingOf(rows, opp.team_id) : null
              return (
                <Link
                  key={m.id}
                  to={`/matches/${m.id}`}
                  className="flex items-center gap-3 px-4 py-3 hover:bg-accent/40"
                >
                  <span className="w-14 shrink-0">
                    <span className="block text-[11px] font-bold text-muted-foreground">
                      MD{m.round + 1}
                    </span>
                    <span className="block text-[13px] font-semibold">
                      {format(new Date(m.starts_at), 'd MMM')}
                    </span>
                  </span>
                  <Avatar name={oppName} size="lg" className="size-9 rounded-xl text-xs" />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-sm font-semibold">{oppName}</span>
                    {st && (
                      <span className="block text-xs text-muted-foreground">
                        {st.position}
                        {ordinalSuffix(st.position)} · {st.row.points} pts
                      </span>
                    )}
                  </span>
                </Link>
              )
            })}
          </RowCard>
        </Section>
      )}
    </div>
  )
}

function Stat({ v, l }: { v: string | number; l: string }) {
  return (
    <div>
      <div className="font-display text-lg font-extrabold">{v}</div>
      <div className="text-[11px] text-background/70">{l}</div>
    </div>
  )
}

function signed(n: number): string {
  return n > 0 ? `+${n}` : `${n}`
}
