import { ChevronRight, MapPin, Trophy } from 'lucide-react'
import type { components } from '@/types/api'
import { cn } from '@/lib/utils'
import { sideDisplayName } from '@/lib/members'
import { matchHeadline, singleGamePoints } from '@/lib/score'
import {
  gamePointLabel,
  gameRow,
  gamesInSet,
  racketFormat,
  racketScoreFrom,
  racketSport,
  scoredInSets,
} from '@/lib/racket'
import { cricketScoreFrom } from '@/lib/cricketScore'
import { useMatchScore } from '@/hooks/useMatchScore'
import { scheduledDateTime } from '@/lib/datetime'
import { sportLabel } from '@/lib/sports'
import { roundLabel, tournamentFormatLabel } from '@/lib/tournaments'

type FeedTournament = components['schemas']['FeedTournament']
type TournamentMatchSummary = components['schemas']['TournamentMatchSummary']

type TileState = 'open' | 'upcoming' | 'live' | 'between' | 'complete'

/** Which of the tile's designs applies: collecting entries, fixed and not yet
 *  started, a game on now, between games, or finished. */
function tournamentTileState(tile: FeedTournament, now = Date.now()): TileState {
  const status = tile.tournament.status
  if (status === 'open') return 'open'
  if (status === 'completed') return 'complete'
  if (tile.matches.some((m) => m.status === 'in_progress')) return 'live'
  const started = tile.completed_matches > 0
  const nextStart = Math.min(...tile.matches.map((m) => new Date(m.starts_at).getTime()))
  if (!started && tile.matches.length > 0 && nextStart > now) return 'upcoming'
  return 'between'
}

/** "Quarter-finals", "Matchday 3", "Round 2": the round the tile is showing. */
function roundTitle(tile: FeedTournament): string | null {
  if (tile.current_round == null) return null
  const round = tile.current_round
  if (tile.tournament.format === 'knockout') {
    const label = roundLabel(round, tile.round_count)
    return label === 'Final' ? 'Final' : label.endsWith('final') ? `${label}s` : label
  }
  return tile.tournament.format === 'rotating' ? `Round ${round + 1}` : `Matchday ${round + 1}`
}

/** Who won a finished tournament: the final's winner in a knockout, or a
 *  league's clear leader. A rotating tournament names nobody. */
function champion(tile: FeedTournament): string | null {
  if (tile.tournament.status !== 'completed') return null
  if (tile.tournament.format === 'league') {
    const [first, second] = tile.standings
    if (!first) return null
    const level = second && second.points === first.points && second.won === first.won
    return level ? null : first.name
  }
  if (tile.tournament.format !== 'knockout') return null
  const final = tile.matches[tile.matches.length - 1]
  const winner = final?.confirmed_score?.winner_side_id
  if (!final || !winner) return null
  return sideDisplayName(final.sides.find((s) => s.id === winner)) ?? null
}

/** The most results a finished knockout lists on its tile. */
const RESULTS_LIMIT = 7

/** A finished knockout's results by round, the final first. */
function resultsByRound(tile: FeedTournament) {
  const newestFirst = [...tile.matches].reverse().slice(0, RESULTS_LIMIT)
  const rounds = [...new Set(newestFirst.map((m) => m.round))]
  return rounds.map((round) => {
    const matches = newestFirst.filter((m) => m.round === round).reverse()
    const label = roundLabel(round, tile.round_count)
    return { round, matches, label: matches.length > 1 && label.endsWith('final') ? `${label}s` : label }
  })
}

function StandingsBox({ tile }: { tile: FeedTournament }) {
  if (tile.standings.length === 0) return null
  const league = tile.tournament.format === 'league'
  const columns = league ? (['P', 'W', 'D', 'L', 'Pts'] as const) : (['P', 'W', 'L'] as const)
  const value = { P: 'played', W: 'won', D: 'drawn', L: 'lost', Pts: 'points' } as const
  const more = tile.standings_count - tile.standings.length
  return (
    <div className="flex flex-col gap-0.5 rounded-2xl bg-background px-3.5 py-2">
      <div className="flex items-center gap-2 text-[11px] font-bold uppercase tracking-wide text-muted-foreground">
        <span className="min-w-0 flex-1">Final table</span>
        {columns.map((c) => (
          <span key={c} className="w-6 text-center">
            {c}
          </span>
        ))}
      </div>
      {tile.standings.map((row, i) => (
        <div key={row.entrant_id} className="flex items-center gap-2 py-1.5 text-sm">
          <span className="w-4 shrink-0 text-xs font-bold text-muted-foreground">{i + 1}</span>
          <span className="min-w-0 flex-1 truncate font-bold">{row.name}</span>
          {columns.map((c) => (
            <span
              key={c}
              className={cn('w-6 text-center', c === 'Pts' ? 'font-extrabold' : 'text-muted-foreground')}
            >
              {row[value[c]]}
            </span>
          ))}
        </div>
      ))}
      {more > 0 && <span className="pb-1 text-xs text-muted-foreground">+{more} more</span>}
    </div>
  )
}

/** Time until `iso`, as "47m" / "3h" / "2d". */
function countdown(iso: string, now: number): string {
  const mins = Math.max(0, Math.round((new Date(iso).getTime() - now) / 60000))
  if (mins < 60) return `${mins}m`
  if (mins < 48 * 60) return `${Math.round(mins / 60)}h`
  return `${Math.round(mins / 1440)}d`
}

const ACCENT: Record<TileState, string | undefined> = {
  open: 'var(--primary)',
  upcoming: 'var(--warning)',
  live: 'var(--destructive)',
  between: 'var(--primary)',
  complete: undefined,
}

function Pill({ children, tone }: { children: React.ReactNode; tone: 'blue' | 'amber' | 'red' | 'grey' }) {
  return (
    <span
      className={cn(
        'inline-flex h-6 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full px-2.5 text-[11px] font-bold tracking-wide',
        tone === 'blue' && 'bg-primary/10 text-primary',
        tone === 'amber' && 'bg-warning text-warning-foreground',
        tone === 'red' && 'bg-destructive text-white',
        tone === 'grey' && 'bg-border text-ink-mid',
      )}
    >
      {tone === 'red' || tone === 'amber' ? <span className="size-1.5 rounded-full bg-current" /> : null}
      {children}
    </span>
  )
}

type Score = components['schemas']['Score']

type Rules = Pick<components['schemas']['Match'], 'match_type' | 'format'>

/** What a side's score reads as on a fixture line: runs/wickets per innings
 *  for cricket, else the match's headline figure. */
function sideScore(rules: Rules, score: Score, sideId: string, isLive: boolean): string {
  const cricket = cricketScoreFrom(score)
  if (cricket) {
    const innings = cricket.innings.filter((i) => i.batting_side_id === sideId)
    return innings.map((i) => `${i.runs}/${i.wickets}`).join(' & ') || '-'
  }
  const sport = racketSport(rules.match_type)
  const single = sport && isLive ? singleGamePoints(rules, score) : null
  if (sport && single) {
    // A live one-game match reads its points the way its format does.
    const theirs = Object.entries(single).find(([id]) => id !== sideId)?.[1] ?? 0
    return gamePointLabel(single[sideId] ?? 0, theirs, racketFormat(sport, rules.format))
  }
  return String(matchHeadline(rules, score)[sideId] ?? 0)
}

/** The games of the set, or points of the game, a live racket match is on.
 *  `null` when the headline figure already says it, or for other sports. */
function inProgress(rules: Rules, score: Score, a: string, b: string): string | null {
  const racket = racketScoreFrom(score)
  if (!racket || singleGamePoints(rules, score)) return null
  if (!scoredInSets(racket)) return `${gameRow(racket, a).points}–${gameRow(racket, b).points}`
  const current = (racket.sets_won[a] ?? 0) + (racket.sets_won[b] ?? 0)
  return `${gamesInSet(racket, a, current)}–${gamesInSet(racket, b, current)}`
}

/** One fixture as a compact line: status, home, score, away. */
function FixtureLine({ match, rules }: { match: TournamentMatchSummary; rules: Rules }) {
  const [a, b] = match.sides
  const isLive = match.status === 'in_progress'
  // A game in progress keeps its score on the live record: `confirmed_score`
  // is only written once it finishes.
  const liveScore = useMatchScore(match.id, { enabled: isLive, refetchInterval: 20000 })
  const score = (isLive ? liveScore.data : null) ?? match.confirmed_score?.score
  const winner = match.confirmed_score?.winner_side_id
  const time = new Date(match.starts_at).toLocaleTimeString(undefined, {
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  })
  const status = isLive
    ? 'LIVE'
    : match.status === 'completed'
      ? 'FT'
      : match.status === 'cancelled'
        ? 'OFF'
        : time
  const name = (s: typeof a) => sideDisplayName(s) ?? 'TBC'
  const current = isLive && score && a && b ? inProgress(rules, score, a.id, b.id) : null
  return (
    <div className="flex items-center gap-1.5 rounded-[10px] px-2.5 py-2 text-sm">
      <span
        className={cn(
          'w-12 shrink-0 whitespace-nowrap text-xs font-bold',
          isLive ? 'text-destructive' : 'text-muted-foreground',
        )}
      >
        {status}
      </span>
      <span
        className={cn(
          'min-w-0 flex-1 truncate text-right',
          winner && winner !== a?.id ? 'font-medium text-muted-foreground' : 'font-bold',
        )}
      >
        {name(a)}
      </span>
      <span className="flex min-w-14 shrink-0 flex-col items-center whitespace-nowrap font-display font-extrabold leading-tight">
        {match.status !== 'scheduled' && score && a && b
          ? `${sideScore(rules, score, a.id, isLive)} – ${sideScore(rules, score, b.id, isLive)}`
          : 'v'}
        {current && <span className="text-[11px] font-bold text-muted-foreground">{current}</span>}
      </span>
      <span
        className={cn(
          'min-w-0 flex-1 truncate',
          winner && winner !== b?.id ? 'font-medium text-muted-foreground' : 'font-bold',
        )}
      >
        {name(b)}
      </span>
    </div>
  )
}

function FixtureBox({
  label,
  matches,
  rules,
}: {
  label: string
  matches: TournamentMatchSummary[]
  rules: Rules
}) {
  if (matches.length === 0) return null
  return (
    <div className="flex flex-col gap-0.5 rounded-2xl bg-background px-1 py-2">
      <span className="px-2.5 pb-0.5 text-[11px] font-bold uppercase tracking-wide text-muted-foreground">
        {label}
      </span>
      {matches.map((m) => (
        <FixtureLine key={m.id} match={m} rules={rules} />
      ))}
    </div>
  )
}

/**
 * A tournament in the feed: one tile standing in for the tournament's matches
 * within 24 hours of its first round, through its states — taking entries,
 * about to start, live, between games and complete. Later matches are
 * separate match cards with a tournament strip.
 */
export function TournamentFeedCard({
  tile,
  onOpen,
  className,
}: {
  tile: FeedTournament
  onOpen: () => void
  className?: string
}) {
  const now = Date.now()
  const t = tile.tournament
  const rules: Rules = { match_type: t.match_type, format: t.match_format }
  const state = tournamentTileState(tile, now)
  const liveCount = tile.matches.filter((m) => m.status === 'in_progress').length
  const title = roundTitle(tile)
  const played = tile.matches.filter((m) => m.status === 'completed').length
  const crowned = champion(tile)

  const pill =
    state === 'open' ? (
      <Pill tone="blue">OPEN</Pill>
    ) : state === 'upcoming' ? (
      <Pill tone="amber">IN {countdown(tile.matches[0].starts_at, now).toUpperCase()}</Pill>
    ) : state === 'live' ? (
      <Pill tone="red">{liveCount} LIVE</Pill>
    ) : state === 'between' ? (
      <Pill tone="blue">{title?.toUpperCase() ?? 'IN PROGRESS'}</Pill>
    ) : (
      <Pill tone="grey">COMPLETE</Pill>
    )

  const entries = t.max_teams ? Math.min(100, (t.entry_count / t.max_teams) * 100) : null

  return (
    <div
      className={cn('overflow-hidden rounded-2xl border bg-card text-card-foreground', className)}
      style={ACCENT[state] ? { boxShadow: `inset 0 3px 0 0 ${ACCENT[state]}` } : undefined}
    >
      <button type="button" onClick={onOpen} className="flex w-full flex-col gap-4 p-4 text-left">
        <div className="flex items-center gap-3">
          <span className="flex size-10 shrink-0 items-center justify-center rounded-full bg-primary/10 text-primary">
            <Trophy className="size-5" aria-hidden />
          </span>
          <span className="flex min-w-0 flex-1 flex-col">
            <span className="truncate text-base font-bold">{t.name}</span>
            <span className="truncate text-[13px] text-muted-foreground">
              {tournamentFormatLabel(t.format)} · {sportLabel(t.match_type)}
              {state !== 'open' && t.format !== 'rotating' ? ` · ${t.entry_count} teams` : ''}
            </span>
          </span>
          {pill}
        </div>

        {state === 'open' && (
          <>
            <div className="flex flex-col gap-1.5">
              <div className="flex justify-between text-[13px] text-muted-foreground">
                <span className="font-semibold text-foreground">
                  {entries != null
                    ? `${t.entry_count} of ${t.max_teams} ${t.entry_audience === 'players' ? 'players' : 'teams'} in`
                    : `${t.entry_count} ${t.entry_audience === 'players' ? 'players' : 'teams'} in`}
                </span>
                {entries != null && t.max_teams != null && (
                  <span>{Math.max(0, t.max_teams - t.entry_count)} spots left</span>
                )}
              </div>
              {entries != null && (
                <div className="h-1 overflow-hidden rounded-full bg-border">
                  <div className="h-1 rounded-full bg-primary" style={{ width: `${entries}%` }} />
                </div>
              )}
            </div>
            <div className="flex items-center gap-2 rounded-xl bg-background px-3 py-2.5 text-sm">
              <span className="text-muted-foreground">Starts</span>
              <span className="font-semibold">{scheduledDateTime(t.first_round_starts_at)}</span>
            </div>
          </>
        )}

        {state === 'upcoming' && (
          <>
            <div className="flex items-center gap-2 rounded-xl bg-warning/15 px-3 py-2.5 text-sm">
              <span>
                Starts <b className="font-semibold">{scheduledDateTime(tile.matches[0].starts_at)}</b>
              </span>
            </div>
            <FixtureBox rules={rules} label={title ?? 'Fixtures'} matches={tile.matches} />
          </>
        )}

        {(state === 'live' || state === 'between') && (
          <>
            {title && (
              <div className="flex flex-col gap-1.5">
                <div className="flex justify-between text-[13px] text-muted-foreground">
                  <span className="font-semibold text-foreground">{title}</span>
                  <span>
                    {played} of {tile.matches.length} played
                  </span>
                </div>
                <div className="h-1 overflow-hidden rounded-full bg-border">
                  <div
                    className={cn(
                      'h-1 rounded-full',
                      state === 'live' ? 'bg-destructive' : 'bg-primary',
                    )}
                    style={{ width: `${(played / Math.max(1, tile.matches.length)) * 100}%` }}
                  />
                </div>
              </div>
            )}
            <FixtureBox rules={rules} label={t.format === 'rotating' ? 'Current round' : (title ?? 'Fixtures')} matches={tile.matches} />
            {tile.upcoming.length > 0 && tile.current_round != null && (
              <FixtureBox
                rules={rules}
                label={`Next · ${roundLabel(tile.current_round + 1, tile.round_count)}`}
                matches={tile.upcoming}
              />
            )}
          </>
        )}

        {state === 'complete' && (
          <>
            {crowned && (
              <div className="flex items-center gap-3 rounded-2xl bg-warning/15 p-3.5">
                <span className="flex size-11 shrink-0 items-center justify-center rounded-full bg-warning text-warning-foreground">
                  <Trophy className="size-6" aria-hidden />
                </span>
                <span className="flex flex-col">
                  <span className="text-xs font-bold tracking-wide text-muted-foreground">CHAMPIONS</span>
                  <span className="font-display text-2xl font-extrabold">{crowned}</span>
                </span>
              </div>
            )}
            {t.format === 'knockout' ? (
              <>
                {resultsByRound(tile).map((r) => (
                  <FixtureBox key={r.round} rules={rules} label={r.label} matches={r.matches} />
                ))}
                {tile.matches.length > RESULTS_LIMIT && (
                  <span className="-mt-2 text-xs text-muted-foreground">
                    +{tile.matches.length - RESULTS_LIMIT} earlier games
                  </span>
                )}
              </>
            ) : (
              <StandingsBox tile={tile} />
            )}
          </>
        )}

        {t.location && state !== 'complete' && (
          <div className="flex items-center gap-2 rounded-xl bg-background px-3 py-2.5 text-sm">
            <MapPin className="size-4 shrink-0 text-muted-foreground" aria-hidden />
            <span className="truncate">{t.location.text}</span>
          </div>
        )}

        <span className="flex items-center gap-0.5 text-sm font-semibold text-primary">
          View tournament <ChevronRight className="size-4" aria-hidden />
        </span>
      </button>
    </div>
  )
}
