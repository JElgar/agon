import { useState } from 'react'
import { Check, ChevronRight, MapPin, Share2, Trophy } from 'lucide-react'
import { useNavigate } from 'react-router-dom'
import type { components } from '@/types/api'
import { GameScores } from '@/components/agon/GameScores'
import { Avatar } from '@/components/agon/Avatar'
import { cn } from '@/lib/utils'
import { sideDisplayName } from '@/lib/members'
import { gameColumns, matchHeadline, singleGamePoints } from '@/lib/score'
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

type Headline = { label: string; name: string; note?: string }

/** Who a finished tournament is about: the final's winner in a knockout, else
 *  whoever leads the table, naming everyone level at the top. */
function headline(tile: FeedTournament): Headline | null {
  const t = tile.tournament
  if (t.status !== 'completed') return null
  const champions = t.entry_audience === 'players' && t.format === 'knockout' ? 'CHAMPION' : 'CHAMPIONS'
  if (t.format === 'knockout') {
    const final = tile.matches[tile.matches.length - 1]
    const winner = final?.confirmed_score?.winner_side_id
    const name = winner ? sideDisplayName(final.sides.find((s) => s.id === winner)) : null
    return name ? { label: champions, name } : null
  }
  const [first, second] = tile.standings
  if (!first) return null
  const rotating = t.format === 'rotating'
  if (tile.leaders_count > 1) {
    const two = tile.leaders_count === 2 && second
    return {
      label: rotating ? 'TIED ON WINS' : 'TIED ON POINTS',
      name: two ? `${first.name} and ${second.name}` : `${tile.leaders_count}-way tie`,
      note: rotating ? `${first.won} wins each` : `${first.points} points each`,
    }
  }
  return rotating
    ? { label: 'MOST WINS', name: first.name, note: `${first.won} wins from ${first.played} rounds` }
    : { label: champions, name: first.name, note: `${first.points} points from ${first.played} games` }
}

/** The champion's matches, the final first. Just the final without one. */
function roadToTitle(tile: FeedTournament): TournamentMatchSummary[] {
  const final = tile.matches[tile.matches.length - 1]
  if (!final) return []
  const winner = final.sides.find((s) => s.id === final.confirmed_score?.winner_side_id)
  if (!winner) return [final]
  // Sides are new in every match, so the champion is followed by team or name.
  const champion = winner.team_id ?? sideDisplayName(winner)
  return tile.matches.filter((m) => m.sides.some((s) => (s.team_id ?? sideDisplayName(s)) === champion)).reverse()
}

/** "Final", "Semi", "QF", else the round's number. */
function roundTag(round: number, totalRounds: number): string {
  const label = roundLabel(round, totalRounds)
  if (label === 'Semi-final') return 'Semi'
  if (label === 'Quarter-final') return 'QF'
  return label === 'Final' ? label : `R${round + 1}`
}

/** The top of a finished league or rotating tournament's table, with the
 *  viewer's row below it if they're further down. */
function StandingsBox({ tile }: { tile: FeedTournament }) {
  if (tile.standings.length === 0) return null
  type Row = FeedTournament['standings'][number]
  const rotating = tile.tournament.format === 'rotating'
  const goals = !rotating && tile.standings.some((r) => r.goal_difference != null)
  const signed = (n: number) => (n > 0 ? `+${n}` : String(n).replace('-', '−'))
  const columns: { title: string; value: (row: Row) => string | number }[] = rotating
    ? [
        { title: 'P', value: (r) => r.played },
        { title: 'W', value: (r) => r.won },
        { title: '%', value: (r) => (r.played ? Math.round((r.won / r.played) * 100) : 0) },
      ]
    : [
        { title: 'P', value: (r) => r.played },
        goals
          ? { title: 'GD', value: (r) => signed(r.goal_difference ?? 0) }
          : { title: 'W', value: (r) => r.won },
        { title: 'PTS', value: (r) => r.points },
      ]
  return (
    <div className="flex flex-col gap-0.5 rounded-2xl bg-background px-1 py-2">
      <div className="flex gap-2 px-2.5 pb-0.5 text-[11px] font-bold tracking-wide text-muted-foreground">
        <span className="min-w-0 flex-1">FINAL TABLE</span>
        {columns.map((c) => (
          <span key={c.title} className="w-8 text-right">
            {c.title}
          </span>
        ))}
      </div>
      {tile.standings.map((row, i) => (
        <div key={row.entrant_id} className="contents">
          {row.is_viewer && i >= 3 && <span className="text-center text-xs text-muted-foreground">···</span>}
          <div className={cn('flex items-center gap-2 rounded-[10px] px-2.5 py-2', row.is_viewer && 'bg-primary/10')}>
            <span className="w-3.5 shrink-0 text-[13px] font-bold text-muted-foreground">{row.rank}</span>
            <span className="min-w-0 flex-1 truncate text-[15px] font-bold">
              {row.is_viewer && rotating ? 'You' : row.name}
            </span>
            {columns.map((c, col) => (
              <span
                key={c.title}
                className={cn(
                  'w-8 text-right',
                  col === columns.length - 1 ? 'text-[15px] font-extrabold' : 'text-[13px] text-muted-foreground',
                )}
              >
                {c.value(row)}
              </span>
            ))}
          </div>
        </div>
      ))}
    </div>
  )
}

/** "Zak top scorer · 5 goals · 7 games played". */
function GamesLine({ tile }: { tile: FeedTournament }) {
  const scorer = tile.top_scorer
  const games = `${tile.completed_matches} ${tile.completed_matches === 1 ? 'game' : 'games'} played`
  if (!scorer) return <span className="text-[13px] text-muted-foreground">{games}</span>
  return (
    <span className="flex items-center gap-2 text-[13px] text-muted-foreground">
      <Avatar name={scorer.name} size="sm" />
      <span className="min-w-0">
        <b className="font-bold text-foreground">{scorer.name}</b> top scorer · {scorer.goals}{' '}
        {scorer.goals === 1 ? 'goal' : 'goals'} · {games}
      </span>
    </span>
  )
}

/** Links into the finished tournament, and share. */
function CompleteFooter({ tile }: { tile: FeedTournament }) {
  const navigate = useNavigate()
  const [copied, setCopied] = useState(false)
  const format = tile.tournament.format
  const links = [
    { tab: 'table', label: format === 'knockout' ? 'Bracket' : 'Table' },
    format === 'rotating' ? { tab: 'rounds', label: 'Rounds' } : { tab: 'matches', label: 'Matches' },
  ]
  const share = async () => {
    const url = `${window.location.origin}/tournaments/${tile.id}`
    if (navigator.share) {
      try {
        await navigator.share({ title: tile.tournament.name, url })
        return
      } catch {
        // Dismissed or failed: copy the link instead.
      }
    }
    try {
      await navigator.clipboard.writeText(url)
      setCopied(true)
      setTimeout(() => setCopied(false), 2000)
    } catch {
      window.prompt('Copy this tournament link:', url)
    }
  }
  return (
    <div className="mx-4 flex items-center gap-1 border-t py-1">
      {links.map((l) => (
        <button
          key={l.tab}
          type="button"
          onClick={() => navigate(`/tournaments/${tile.id}?tab=${l.tab}`)}
          className="flex h-11 items-center gap-0.5 px-2.5 text-sm font-semibold hover:text-primary"
        >
          {l.label} <ChevronRight className="size-4" aria-hidden />
        </button>
      ))}
      <span className="flex-1" />
      <button
        type="button"
        onClick={share}
        className="flex size-11 items-center justify-center rounded-full hover:text-primary"
        aria-label="Share tournament"
      >
        {copied ? <Check className="size-5 text-primary" /> : <Share2 className="size-5" />}
      </button>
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
function FixtureLine({
  match,
  rules,
  tag,
  highlight,
}: {
  match: TournamentMatchSummary
  rules: Rules
  /** Shown in place of the status. */
  tag?: string
  highlight?: boolean
}) {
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
  const status = tag
    ? tag
    : isLive
    ? 'LIVE'
    : match.status === 'completed'
      ? 'FT'
      : match.status === 'cancelled'
        ? 'OFF'
        : time
  const name = (s: typeof a) => sideDisplayName(s) ?? 'TBC'
  const games = match.status !== 'scheduled' && score && a && b ? gameColumns(rules, score) : null
  if (games && score && a && b) {
    const totals = matchHeadline(rules, score)
    return (
      <div className={cn('flex items-center gap-1.5 rounded-[10px] px-2.5 py-2 text-sm', highlight && 'bg-primary/10')}>
        <span
          className={cn(
            'w-12 shrink-0 whitespace-nowrap text-xs font-bold',
            isLive ? 'text-destructive' : 'text-muted-foreground',
          )}
        >
          {status}
        </span>
        <span className="@container flex min-w-0 flex-1 flex-col gap-1">
          {[
            [a, b],
            [b, a],
          ].map(([side, other]) => {
            const lost = !!winner && winner !== side.id
            return (
              <span key={side.id} className="flex items-center gap-1.5">
                <span
                  className={cn('min-w-0 flex-1 truncate', lost ? 'font-medium text-muted-foreground' : 'font-bold')}
                >
                  {name(side)}
                </span>
                <GameScores
                  mine={games[side.id] ?? []}
                  theirs={games[other.id] ?? []}
                  total={totals[side.id] ?? 0}
                  lost={lost}
                  live={isLive}
                  compact
                />
              </span>
            )
          })}
        </span>
      </div>
    )
  }
  const current = isLive && score && a && b ? inProgress(rules, score, a.id, b.id) : null
  return (
    <div className={cn('flex items-center gap-1.5 rounded-[10px] px-2.5 py-2 text-sm', highlight && 'bg-primary/10')}>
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
  const crowned = headline(tile)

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
              {state !== 'open' && (t.format !== 'rotating' || state === 'complete')
                ? ` · ${t.entry_count} ${t.entry_audience === 'players' ? 'players' : 'teams'}`
                : ''}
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
                <span className="flex min-w-0 flex-col">
                  <span className="text-xs font-bold tracking-wide text-muted-foreground">{crowned.label}</span>
                  <span className="font-display text-2xl font-extrabold">{crowned.name}</span>
                  {crowned.note && <span className="text-[13px] text-muted-foreground">{crowned.note}</span>}
                </span>
              </div>
            )}
            {t.format === 'knockout' ? (
              <div className="flex flex-col gap-0.5 rounded-2xl bg-background px-1 py-2">
                <span className="px-2.5 pb-0.5 text-[11px] font-bold uppercase tracking-wide text-muted-foreground">
                  {crowned ? 'Road to the title' : 'Final'}
                </span>
                {roadToTitle(tile).map((m, i) => (
                  <FixtureLine
                    key={m.id}
                    match={m}
                    rules={rules}
                    tag={roundTag(m.round, tile.round_count)}
                    highlight={i === 0}
                  />
                ))}
              </div>
            ) : (
              <StandingsBox tile={tile} />
            )}
            {t.format !== 'rotating' && <GamesLine tile={tile} />}
          </>
        )}

        {t.location && state !== 'complete' && (
          <div className="flex items-center gap-2 rounded-xl bg-background px-3 py-2.5 text-sm">
            <MapPin className="size-4 shrink-0 text-muted-foreground" aria-hidden />
            <span className="truncate">{t.location.text}</span>
          </div>
        )}

        {state !== 'complete' && (
          <span className="flex items-center gap-0.5 text-sm font-semibold text-primary">
            View tournament <ChevronRight className="size-4" aria-hidden />
          </span>
        )}
      </button>
      {state === 'complete' && <CompleteFooter tile={tile} />}
    </div>
  )
}
