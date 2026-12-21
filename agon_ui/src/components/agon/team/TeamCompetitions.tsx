import { useState, type ReactNode } from 'react'
import { useQueries } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { format } from 'date-fns'
import { ChevronRight, Handshake, Trophy, Users } from 'lucide-react'
import type { components } from '@/types/api'
import { cn } from '@/lib/utils'
import {
  ordinalSuffix,
  standingOf,
  standingsQuery,
  TOURNAMENT_STATUS_LABEL,
  useTeamTournaments,
} from '@/lib/teamTournaments'

type TeamSummary = components['schemas']['TeamSummary']

/** At most this many boxes; extra leagues and cups go behind "All competitions". */
const MAX_BOXES = 4

/**
 * The team's competitions as boxes: leagues and cups (live first), then
 * Friendlies and Squad games when the team has played them — at most 4,
 * with any extra leagues and cups behind "All competitions". Leagues open
 * the team-in-a-league page, cups the tournament, and Friendlies / Squad
 * games their own pages. Friendlies and Squad games are the summary's
 * `friendly` / `squad` records for the selected sport.
 */
export function TeamCompetitions({
  teamId,
  summary,
  action,
}: {
  teamId: string
  summary: TeamSummary | undefined
  /** A link in the section header (the squad layout's "All N matches ›"). */
  action?: ReactNode
}) {
  const [showAll, setShowAll] = useState(false)
  const tournaments = useTeamTournaments(teamId).data ?? []
  const leagues = tournaments.filter((t) => t.format === 'league')
  const standings = useQueries({
    queries: leagues.map((t) => standingsQuery(t.tournament_id)),
  })
  const standingById = new Map(
    leagues.map((t, i) => [t.tournament_id, standingOf(standings[i]?.data?.rows ?? [], teamId)]),
  )

  const friendly = summary?.friendly
  const squad = summary?.squad
  const hasFriendlies = !!friendly && friendly.played > 0
  const hasSquad = !!squad && squad.games > 0
  const next = summary?.next_match
  const nextOf = (kind: string) =>
    next?.kind === kind ? ` · next ${format(new Date(next.starts_at), 'd MMM')}` : ''

  const slots = MAX_BOXES - (hasFriendlies ? 1 : 0) - (hasSquad ? 1 : 0)
  const shown = showAll ? tournaments : tournaments.slice(0, Math.max(0, slots))
  const hidden = tournaments.length - shown.length

  if (tournaments.length === 0 && !hasFriendlies && !hasSquad) return null

  const squadGoals = squad?.stats.football?.goals ?? squad?.stats.netball?.goals

  return (
    <section className="flex flex-col gap-2.5">
      <div className="flex items-center justify-between gap-2 px-1">
        <h2 className="font-display text-lg font-bold">Competitions</h2>
        {hidden > 0 ? (
          <button
            type="button"
            onClick={() => setShowAll(true)}
            className="text-sm font-semibold text-primary"
          >
            All competitions ({tournaments.length}) ›
          </button>
        ) : (
          action
        )}
      </div>

      {shown.map((t) => {
        const status = TOURNAMENT_STATUS_LABEL[t.status] ?? t.status
        if (t.format === 'league') {
          const standing = standingById.get(t.tournament_id)
          const behind = standing && standing.position > 1 ? standing.leader.points - standing.row.points : 0
          return (
            <CompetitionBox
              key={t.tournament_id}
              to={`/teams/${teamId}/league/${t.tournament_id}`}
              badge={
                standing ? (
                  <span className="font-display text-lg font-extrabold">
                    {standing.position}
                    <span className="text-[11px]">{ordinalSuffix(standing.position)}</span>
                  </span>
                ) : (
                  <Trophy className="size-[22px]" />
                )
              }
              badgeClass={standing ? 'bg-foreground text-warning' : 'bg-warning/25 text-foreground'}
              title={t.tournament_name}
              sub={
                standing
                  ? [
                      status,
                      `${standing.row.points} pts from ${standing.row.played}`,
                      behind > 0 ? `${behind} behind 1st` : null,
                    ]
                      .filter(Boolean)
                      .join(' · ')
                  : `League · ${status}`
              }
            />
          )
        }
        return (
          <CompetitionBox
            key={t.tournament_id}
            to={`/tournaments/${t.tournament_id}`}
            badge={<Trophy className="size-[22px]" />}
            badgeClass="bg-warning/25 text-foreground"
            title={t.tournament_name}
            sub={`Cup · ${status}`}
          />
        )
      })}

      {hasFriendlies && (
        <CompetitionBox
          to={`/teams/${teamId}/friendlies`}
          badge={<Handshake className="size-[22px]" />}
          title="Friendlies"
          sub={`${friendly.played} played · ${friendly.won}–${friendly.drawn}–${friendly.lost}${nextOf('friendly')}`}
        />
      )}
      {hasSquad && (
        <CompetitionBox
          to={`/teams/${teamId}/squad-games`}
          badge={<Users className="size-[22px]" />}
          title="Squad games"
          sub={`${squad.games} played${squadGoals !== undefined ? ` · ${squadGoals} goals` : ''}${nextOf('squad')}`}
        />
      )}
    </section>
  )
}

function CompetitionBox({
  to,
  badge,
  badgeClass = 'bg-muted text-muted-foreground',
  title,
  sub,
}: {
  to: string
  badge: ReactNode
  badgeClass?: string
  title: string
  sub: string
}) {
  return (
    <Link
      to={to}
      className="flex items-center gap-3 rounded-[20px] border bg-card px-4 py-3.5 transition-colors hover:bg-accent/40"
    >
      <span
        className={cn('flex size-11 shrink-0 items-center justify-center rounded-[14px]', badgeClass)}
      >
        {badge}
      </span>
      <span className="min-w-0 flex-1">
        <span className="block truncate text-[15px] font-bold">{title}</span>
        <span className="block truncate text-xs text-muted-foreground">{sub}</span>
      </span>
      <ChevronRight className="size-[18px] shrink-0 text-muted-foreground" />
    </Link>
  )
}
