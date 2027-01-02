import { Link } from 'react-router-dom'
import { Trophy } from 'lucide-react'
import { Avatar } from '@/components/agon/Avatar'
import { CARD, FormSection } from '@/components/agon/logmatch/parts'
import { shortDate, timeOfDay } from '@/lib/datetime'
import { sideDisplayName } from '@/lib/members'
import { defaultSquadLabel } from '@/lib/sideColours'
import { sportLabel } from '@/lib/sports'
import type { GoalContributionEntry } from '@/lib/liveScore'
import {
  roundLabel,
  tournamentFormatLabel,
  type Tournament,
  type TournamentEntry,
  type TournamentMatchSummary,
} from '@/lib/tournaments'
import type { TournamentResult } from '@/lib/tournamentResult'
import { cn } from '@/lib/utils'
import type { EntrantDisplay } from '@/pages/TournamentEntriesPage'

/** The status pill, name and "format · sport" line at the top of the page. */
export function TournamentTitle({
  tournament,
  matches,
}: {
  tournament: Tournament
  matches: TournamentMatchSummary[]
}) {
  const { status, format, entry_count, entry_audience } = tournament
  const audience = entry_audience === 'teams' ? 'team' : 'player'
  const ended = status === 'completed' || status === 'cancelled'
  return (
    <div className="flex flex-col gap-1.5 px-1">
      <span
        className={cn(
          'inline-flex h-[26px] w-fit items-center rounded-full px-2.5 text-[11px] font-bold uppercase tracking-wide',
          status === 'completed'
            ? 'bg-border text-ink-mid'
            : status === 'cancelled'
              ? 'bg-destructive/10 text-destructive'
              : 'bg-primary/10 text-primary',
        )}
      >
        {statusPill(tournament, matches)}
      </span>
      <h1 className="font-display text-[26px] font-extrabold leading-tight">{tournament.name}</h1>
      <p className="text-[13px] font-semibold text-muted-foreground">
        {tournamentFormatLabel(format)} · {sportLabel(tournament.match_type)}
        {ended && format !== 'rotating' && ` · ${entry_count} ${audience}${entry_count === 1 ? '' : 's'}`}
        {status === 'in_progress' && ' · In progress'}
      </p>
    </div>
  )
}

/** "Open · 8 joined", "Matchday 3 of 5", "Semi-finals" or how it ended. */
function statusPill(tournament: Tournament, matches: TournamentMatchSummary[]): string {
  if (tournament.status === 'completed') return 'Complete'
  if (tournament.status === 'cancelled') return 'Cancelled'
  if (tournament.status === 'open') {
    const joined = tournament.entry_audience === 'players' ? 'joined' : 'entered'
    return `Open · ${tournament.entry_count} ${joined}`
  }
  if (matches.length === 0) return 'In progress'
  const rounds = new Set(matches.map((m) => m.round)).size
  const unplayed = matches.filter((m) => m.status !== 'completed' && m.status !== 'cancelled')
  const current = Math.min(...(unplayed.length ? unplayed : matches).map((m) => m.round))
  if (tournament.format === 'rotating') return `Round ${Math.max(...matches.map((m) => m.round)) + 1}`
  if (tournament.format === 'league') return `Matchday ${current + 1} of ${rounds}`
  const label = roundLabel(current, rounds)
  return label.endsWith('final') && label !== 'Final' ? `${label}s` : label
}

export function ChampionBanner({ result }: { result: TournamentResult }) {
  return (
    <div className="flex items-center gap-3 rounded-[14px] bg-warning/15 p-3.5">
      <span className="flex size-11 shrink-0 items-center justify-center rounded-full bg-warning text-warning-foreground">
        <Trophy className="size-[22px]" />
      </span>
      <div className="min-w-0">
        <p className="text-xs font-bold uppercase tracking-wide text-muted-foreground">{result.label}</p>
        <p className="font-display text-2xl font-extrabold leading-tight">{result.name}</p>
        <p className="text-[13px] text-muted-foreground">{result.detail}</p>
      </div>
    </div>
  )
}

export function CancelledNotice({ played }: { played: boolean }) {
  return (
    <div className="rounded-[14px] bg-destructive/10 p-3.5 text-sm text-destructive">
      <p className="font-bold">Cancelled by the organiser.</p>
      <p>{played ? 'No champion. Results already played are kept.' : 'No games were played.'}</p>
    </div>
  )
}

/** A cancelled tournament's fixtures: the results that stand, then the games
 *  that won't happen. */
export function CancelledMatches({
  matches,
  renderPlayed,
}: {
  matches: TournamentMatchSummary[]
  renderPlayed: (match: TournamentMatchSummary) => React.ReactNode
}) {
  const played = matches.filter((m) => m.status === 'completed')
  const notPlayed = matches.filter((m) => m.status !== 'completed')
  return (
    <div className="flex flex-col gap-4">
      {played.length > 0 && <FormSection title="Played">{played.map(renderPlayed)}</FormSection>}
      {notPlayed.length > 0 && (
        <FormSection title="Not played">
          {notPlayed.map((m) => (
            <Link
              key={m.id}
              to={`/matches/${m.id}`}
              className="flex items-center justify-between gap-3 rounded-[14px] border border-dashed px-3 py-2.5 text-sm font-semibold text-muted-foreground"
            >
              <span className="truncate">
                {m.sides.map((s) => sideDisplayName(s) ?? 'To be decided').join(' v ')}
              </span>
              <span className="shrink-0">Cancelled</span>
            </Link>
          ))}
        </FormSection>
      )}
    </div>
  )
}

/** When the first round is, shown before the tournament starts. */
export function FirstRound({ tournament }: { tournament: Tournament }) {
  return (
    <p className="px-1 text-sm">
      <span className="font-semibold">
        {tournament.format === 'league' ? 'Matchday 1' : 'First round'}{' '}
        {shortDate(tournament.first_round_starts_at)}
      </span>{' '}
      · {timeOfDay(tournament.first_round_starts_at)}
    </p>
  )
}

function PeopleRows({
  rows,
}: {
  rows: { id: string; name: string; imageUrl?: string; meta?: string }[]
}) {
  return (
    <div className={cn(CARD, 'gap-0 py-1')}>
      {rows.map((r) => (
        <div key={r.id} className="flex items-center gap-2.5 border-b py-2 last:border-b-0">
          <Avatar name={r.name} imageUrl={r.imageUrl} size="md" />
          <span className="flex-1 truncate text-sm font-semibold">{r.name}</span>
          {r.meta && <span className="text-xs text-muted-foreground">{r.meta}</span>}
        </div>
      ))}
    </div>
  )
}

function entrantRow(e: TournamentEntry, displays: Map<string, EntrantDisplay>, meta?: string) {
  const display = displays.get(e.entrant_id)
  return {
    id: e.entrant_id,
    name: e.display_name ?? display?.name ?? e.entrant_id,
    imageUrl: display?.imageUrl,
    meta,
  }
}

/** Who's in before the tournament starts. Teamless players are grouped into
 *  the squads picked so far, with those still to be placed listed by name. */
export function EnteredSoFar({
  tournament,
  entries,
  displays,
}: {
  tournament: Tournament
  entries: TournamentEntry[]
  displays: Map<string, EntrantDisplay>
}) {
  if (entries.length === 0) return null
  const squads = [...new Set(entries.flatMap((e) => (e.squad != null ? [e.squad] : [])))].sort(
    (a, b) => a - b,
  )
  if (tournament.entry_audience !== 'players' || squads.length === 0) {
    return (
      <FormSection title="Who's entered">
        <PeopleRows
          rows={entries.map((e) =>
            entrantRow(e, displays, e.display_name ? 'Guest' : `Joined ${shortDate(e.created_at)}`),
          )}
        />
      </FormSection>
    )
  }
  const unassigned = entries.filter((e) => e.squad == null)
  return (
    <>
      <FormSection
        title="Squads so far"
        aside={`${entries.length - unassigned.length} of ${entries.length} placed`}
      >
        <div className={cn(CARD, 'gap-0 py-1')}>
          {squads.map((squad) => {
            const label = tournament.squad_labels[String(squad)] ?? defaultSquadLabel(squad)
            const count = entries.filter((e) => e.squad === squad).length
            return (
              <div key={squad} className="flex items-center gap-2.5 border-b py-2.5 last:border-b-0">
                <span
                  className="size-3 shrink-0 rounded-sm"
                  style={{ background: label.colour }}
                  aria-hidden
                />
                <span className="flex-1 truncate text-sm font-semibold">{label.name}</span>
                <span className="text-xs text-muted-foreground">
                  {count} {count === 1 ? 'player' : 'players'}
                </span>
              </div>
            )
          })}
        </div>
      </FormSection>
      {unassigned.length > 0 && (
        <FormSection title="Not in a squad" aside={unassigned.length}>
          <PeopleRows rows={unassigned.map((e) => entrantRow(e, displays, e.display_name && 'Guest'))} />
        </FormSection>
      )}
    </>
  )
}

/** The players in a teamless tournament's winning squad: the squad only exists
 *  inside this tournament, so its name alone says little. */
export function WinningSquad({
  squadTeamId,
  entries,
  displays,
}: {
  squadTeamId: string
  entries: TournamentEntry[]
  displays: Map<string, EntrantDisplay>
}) {
  const squad = squadTeamId.split('.squad')[1]
  const members = entries.filter((e) => squad != null && e.squad === Number(squad))
  if (members.length === 0) return null
  return (
    <FormSection title="Winning squad">
      <PeopleRows rows={members.map((e) => entrantRow(e, displays))} />
    </FormSection>
  )
}

export function TopScorer({ row, sideName }: { row: GoalContributionEntry; sideName?: string }) {
  return (
    <div className="flex items-center gap-3.5 rounded-[20px] bg-foreground p-4 text-background">
      <Avatar
        name={row.name}
        imageUrl={row.avatarUrl}
        size="lg"
        imagePx={56}
        className="size-14 ring-[3px] ring-warning"
      />
      <div className="min-w-0">
        <p className="text-[10.5px] font-extrabold uppercase tracking-wider text-warning">Top scorer</p>
        <p className="truncate font-display text-lg font-extrabold">{row.name}</p>
        <p className="truncate text-xs font-semibold opacity-70">
          {sideName && `${sideName} · `}
          {row.goals} {row.goals === 1 ? 'goal' : 'goals'}, {row.assists}{' '}
          {row.assists === 1 ? 'assist' : 'assists'}
        </p>
      </div>
    </div>
  )
}
