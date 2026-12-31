import { useEffect, useState } from 'react'
import { showsPlayerPictures, SidePlayers } from '@/components/agon/SidePlayers'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Check, ChevronRight, Flame, MailOpen, MessageCircle, Share2, Trophy } from 'lucide-react'
import { Link } from 'react-router-dom'
import type { components } from '@/types/api'
import { isLiveScoredSport } from '@/lib/sports'
import { gamePointLabel, racketFormat, racketLiveExtras, racketSport } from '@/lib/racket'
import { cn } from '@/lib/utils'
import { useToggleLike } from '@/hooks/useToggleLike'
import { isStartingSoon, relativeTime, scheduledDateTime } from '@/lib/datetime'
import { Avatar } from './Avatar'
import { Button } from '@/components/ui/button'
import { SportBadge } from './SportBadge'
import { StatusBadge, matchBadgeStatus } from './StatusBadge'
import { ScoreConfirmationBar } from './ScoreConfirmationBar'
import { MatchHeaderCarousel } from './MatchHeaderCarousel'
import { InvitationResponseDialog } from './InvitationResponseDialog'
import { respondToInvitation } from '@/lib/invitations'
import { LiveMatchBlock } from './live/LiveMatchBlock'
import { CricketMatchBlock } from './live/CricketMatchBlock'
import { NetballMatchBlock } from './live/NetballMatchBlock'
import { CricketScoreBlock } from './CricketScoreBlock'
import { KnownPlayersRow } from './KnownPlayersRow'
import { FootballScorersBySide } from './FootballScorersBySide'
import { NetballScorersBySide } from './NetballScorersBySide'
import {
  FootballFeedCardBody,
  CricketFeedCardBody,
  NetballFeedCardBody,
  TennisFeedCardBody,
  SquashFeedCardBody,
} from './RedesignedSportCard'
import { useMatchScore } from '@/hooks/useMatchScore'
import { footballScoreFrom } from '@/lib/liveScore'
import { netballGoalsFromScore } from '@/lib/score'
import { netballScoreFrom } from '@/lib/netballScore'
import {
  cricketProgressFromScore,
  cricketScoreFrom,
  cricketStateDescription,
} from '@/lib/cricketScore'
import { cricketFormat } from '@/lib/matchFormat'
import {
  displayScore,
  footballGoalsFromScore,
  matchHeadline,
  singleGamePoints,
  headlineLabel,
  setLine,
  decidedSets,
  setsBySide,
} from '@/lib/score'
import {
  myPendingInvitation,
  mySideId,
  orderSidesForViewer,
  sideDisplayName,
  sidePlayerCountLabel,
  sideTeamHint,
} from '@/lib/members'

type Match = components['schemas']['Match']
type FeedMatch = components['schemas']['FeedMatch']
type SearchMatch = components['schemas']['SearchMatch']
type MatchSide = components['schemas']['MatchSide']

export interface MatchCardProps extends React.HTMLAttributes<HTMLDivElement> {
  /** A detail-view `Match` (full roster), a feed's lighter `FeedMatch`, or a
   *  search/profile-activity `SearchMatch` — none of the trimmed shapes
   *  carry the full roster. Every field this card actually reads is present
   *  on all three. */
  match: Match | FeedMatch | SearchMatch
  /** Called when the card body is activated (navigate to match detail). */
  onOpen?: () => void
  /** The signed-in user's id. When they're a participant with a pending score to
   *  respond to, an inline confirm/dispute prompt is shown. */
  currentUserId?: string
}

/** Display label for a side: `sideDisplayName`, or a neutral fallback for
 *  the unlikely case it has nothing to show. */
function sideName(side: MatchSide | undefined, fallback: string): string {
  return sideDisplayName(side) ?? fallback
}

/**
 * Accept/decline prompt for the feed card, shown when the viewer has a
 * pending invitation to this match — takes the same slot as the score
 * confirm bar below, since only one applies at a time: respond to the invite
 * first, and only once joined does confirming the score apply.
 */
function InviteResponseBar({
  match,
  currentUserId,
}: {
  match: Match | FeedMatch | SearchMatch
  currentUserId?: string
}) {
  const queryClient = useQueryClient()
  const [action, setAction] = useState<'accept' | 'decline' | null>(null)
  const invitation = myPendingInvitation(match, currentUserId)

  const respond = useMutation({
    mutationFn: async (response: components['schemas']['InvitationResponse']) => {
      if (!invitation) return
      await respondToInvitation(invitation.id, response)
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['match', match.id] })
      queryClient.invalidateQueries({ queryKey: ['feed'] })
      queryClient.invalidateQueries({ queryKey: ['notifications'] })
      queryClient.invalidateQueries({
        queryKey: ['notifications-unread-count'],
      })
    },
  })

  if (!invitation) return null

  return (
    <>
      <div className="flex items-center justify-between gap-2 rounded-lg border border-primary/30 bg-primary/5 px-3 py-2">
        <p className="flex items-center gap-1.5 text-xs font-medium text-primary">
          <MailOpen className="size-3.5" /> You're invited
        </p>
        <div className="flex gap-1.5">
          <Button
            size="sm"
            className="h-7 px-2.5 text-xs"
            onClick={() => setAction('accept')}
          >
            Accept
          </Button>
          <Button
            size="sm"
            variant="outline"
            className="h-7 px-2.5 text-xs"
            onClick={() => setAction('decline')}
          >
            Decline
          </Button>
        </div>
      </div>
      <InvitationResponseDialog
        open={action !== null}
        onOpenChange={(open) => !open && setAction(null)}
        action={action}
        name={match.name}
        matchId={match.id}
        respond={(response) => respond.mutateAsync(response)}
        onSuccess={() => setAction(null)}
      />
    </>
  )
}

/**
 * Shares a match's detail link via the native share sheet, falling back to a
 * clipboard copy (then a manual prompt) where that's unavailable — mirrors
 * `CopyInviteButton`'s fallback chain, with a transient checkmark standing in
 * for its "Copied!" label since this is an icon-only button.
 */
function ShareMatchButton({ match }: { match: Match | FeedMatch | SearchMatch }) {
  const [copied, setCopied] = useState(false)

  useEffect(() => {
    if (!copied) return
    const id = setTimeout(() => setCopied(false), 2000)
    return () => clearTimeout(id)
  }, [copied])

  const share = async () => {
    // The plain SPA URL — see `inviteLink`'s doc comment (agon_ui/src/lib/
    // members.ts) for how this still gets a rich WhatsApp/etc. preview via
    // agon_ui/nginx.conf without needing a separate share URL.
    const url = `${window.location.origin}/matches/${match.id}`
    if (navigator.share) {
      try {
        await navigator.share({ title: match.name, url })
        return
      } catch {
        // User dismissed the sheet, or share failed — fall through to copy.
      }
    }
    try {
      await navigator.clipboard.writeText(url)
      setCopied(true)
    } catch {
      // Clipboard blocked (e.g. insecure context) — surface the link so the
      // user can copy it manually rather than failing silently.
      window.prompt('Copy this match link:', url)
    }
  }

  return (
    <button
      type="button"
      onClick={share}
      className="flex size-11 items-center justify-center rounded-full transition-colors hover:text-primary"
      aria-label="Share match"
    >
      {copied ? (
        <Check className="size-5 text-primary" />
      ) : (
        <Share2 className="size-5" />
      )}
    </button>
  )
}

/** "Riverside Cup · Round 2": the tournament a match belongs to, linking to
 *  it, with the tournament's state underneath. */
function TournamentStrip({
  tournament,
}: {
  tournament: NonNullable<Match['tournament']>
}) {
  const stage =
    tournament.format === 'league' ? `Matchday ${tournament.round + 1}` : `Round ${tournament.round + 1}`
  const state =
    tournament.status === 'completed'
      ? 'Tournament complete'
      : tournament.status === 'open'
        ? 'Tournament not started'
        : 'Tournament in progress'
  return (
    <Link
      to={`/tournaments/${tournament.tournament_id}`}
      onClick={(e) => e.stopPropagation()}
      className="mx-3.5 mt-3.5 flex items-center gap-2 rounded-xl bg-primary/10 px-3 py-2.5 text-primary"
    >
      <Trophy className="size-4 shrink-0" aria-hidden />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-sm font-bold">
          {tournament.tournament_name} · {stage}
        </span>
        <span className="text-xs font-semibold opacity-80">{state}</span>
      </span>
      <ChevronRight className="size-4 shrink-0" aria-hidden />
    </Link>
  )
}

/**
 * A match card for the feed: the two sides, the score, sport, confirmation
 * state, and social actions. Presentational — data comes from a `Match`
 * (which the feed's `FeedItem_Match` extends); callers wire the action handlers.
 */
export function MatchCard({
  match,
  onOpen,
  currentUserId,
  className,
  ...props
}: MatchCardProps) {
  // The viewer's own side, when resolvable, always renders first (left) —
  // both here and on the match detail page. `orderedMatch` carries the same
  // reordering into the live-score/scorer sub-components below, which each
  // derive their own sideA/sideB straight off `match.sides` — passing this
  // instead of `match` keeps them in sync with the score box without
  // touching their internals (everything they key off is side id, not
  // array position).
  const orderedSides = orderSidesForViewer(match.sides, mySideId(match, currentUserId))
  const orderedMatch = { ...match, sides: orderedSides }
  const [sideA, sideB] = orderedSides
  const scoreInfo = displayScore(match)
  const headline = scoreInfo ? matchHeadline(match, scoreInfo.score) : {}
  const sets = scoreInfo ? setLine(scoreInfo.score, orderedSides) : []

  const nameA = sideName(sideA, 'Side A')
  const nameB = sideName(sideB, 'Side B')
  const aWon = !!scoreInfo?.winnerSideId && scoreInfo.winnerSideId === sideA?.id
  const bWon = !!scoreInfo?.winnerSideId && scoreInfo.winnerSideId === sideB?.id
  // The "X beat Y" headline needs the winner named first, or it reads
  // backwards whenever B is the one who actually won (the score box below
  // stays in match.sides order regardless — only this headline reorders).
  // No winner (tie/vs case) just falls back to A/B order, same as before.
  const winningTeamName = bWon ? nameB : nameA
  const losingTeamName = bWon ? nameA : nameB

  const isCurrentlyLive = isLiveScoredSport(match.match_type) && match.status === 'in_progress'
  // Only fetched while live — a finished match doesn't need it. Football's
  // confirmed/pending `Score.Football` already embeds its goals (see
  // `footballGoalsFromScore`/`FootballScorersBySide` below), and cricket's
  // confirmed `Score.Cricket` already embeds its per-innings detail
  // (`cricketScore` below) — both produced by finishing a live-scored match
  // (see `finishMatch` in `LiveScoringPage`/`CricketLiveScoringPage`), same
  // technique as `MatchDetailPage`'s completed scorecards but without that
  // page's extra `/score` poll, which this compact card doesn't need.
  const scoreQuery = useMatchScore(match.id, {
    enabled: isCurrentlyLive,
    refetchInterval: 20000,
  })
  // Gate on `isCurrentlyLive`, not just "did the fetch return something" —
  // `scoreQuery` is a react-query cache keyed only by match id, shared with
  // `MatchDetailPage`, which fetches it for a *completed* match too (to
  // show the finished scorecard). `enabled: false` only stops a new fetch
  // here; it doesn't hide data another component already populated that
  // cache entry with, so without this guard a card could keep rendering the
  // live block/badge for a match that finished after the card last mounted.
  const footballState = isCurrentlyLive ? footballScoreFrom(scoreQuery.data) : null
  const cricketState = isCurrentlyLive ? cricketScoreFrom(scoreQuery.data) : null
  const netballState = isCurrentlyLive ? netballScoreFrom(scoreQuery.data) : null
  // Goals for a finished football/netball match, read straight off the
  // confirmed/pending score (no fetch) — shown under the plain score box
  // below (the live ticker in `LiveMatchBlock`/`NetballMatchBlock` only
  // renders while still in progress).
  const finishedFootballGoals = scoreInfo && !isCurrentlyLive ? footballGoalsFromScore(scoreInfo.score) : null
  const finishedNetballGoals = scoreInfo && !isCurrentlyLive ? netballGoalsFromScore(scoreInfo.score) : null
  // Resolved server-side on `confirmed_score`/`pending_score` itself (see
  // `Api::hydrate_confirmed_pending_score_players`) — this card's `match` is
  // a `FeedMatch`/`SearchMatch`/`Match`, none of which reliably carry a full
  // player roster to resolve scorer names from locally.
  const finishedFootballScorePlayers =
    scoreInfo && !isCurrentlyLive ? footballScoreFrom(scoreInfo.score)?.players : undefined
  const finishedFootballPeriodTimes =
    scoreInfo && !isCurrentlyLive ? footballScoreFrom(scoreInfo.score)?.period_times : undefined
  const finishedNetballScorePlayers =
    scoreInfo && !isCurrentlyLive ? netballScoreFrom(scoreInfo.score)?.players : undefined
  const finishedNetballPeriodTimes =
    scoreInfo && !isCurrentlyLive ? netballScoreFrom(scoreInfo.score)?.period_times : undefined
  // A cricket match's confirmed score carries its own per-innings detail once
  // it's been live-scored (`Score::Cricket`; see `finishMatch` in
  // `CricketLiveScoringPage`) — a manually-logged result still degrades to
  // the generic totals-only `Score::Simple`.
  const cricketScore = scoreInfo ? cricketScoreFrom(scoreInfo.score) : null
  // A racket sport's running score while it's live, else its result: feeds
  // the tennis/badminton/squash/table_tennis card bodies below. A match
  // started without live scoring may still have a typed-in result.
  const racketScore = (isCurrentlyLive ? scoreQuery.data : null) ?? scoreInfo?.score ?? null
  const racketSets = setsBySide(racketScore)
  const racket = racketSport(match.match_type)
  // A match of one game shows its points as each side's figure.
  const singleGame = racketScore ? singleGamePoints(match, racketScore) : null
  // Squash and table tennis show a pill per game. The others show a column per
  // set or game, unless there are more of those than fit.
  const racketAsPills =
    !!singleGame ||
    match.match_type === 'squash' ||
    match.match_type === 'table_tennis' ||
    Math.max(0, ...Object.values(racketSets ?? {}).map((g) => g.length)) > 5
  // Cricket's own state-of-game line ("England won by 4 wickets" / "...need
  // 200 to win" / "...lead by 30 runs") is a strictly better headline than
  // the generic "beat"/"vs" — it carries the margin, not just the winner —
  // so it takes over the header whenever there's cricket detail (live or
  // confirmed) to derive it from, and the score block below skips repeating
  // it (`showDescription`).
  const cricketFmt = cricketFormat(match.format)
  const cricketDescription = cricketState
    ? cricketStateDescription(
        match,
        { innings: cricketState.innings, awaiting_next_innings: cricketState.awaiting_next_innings ?? true },
        cricketFmt,
      )
    : cricketScore
      ? cricketStateDescription(match, cricketProgressFromScore(cricketScore), cricketFmt)
      : null

  const { like_count, comment_count, i_liked } = match.social
  const toggleLike = useToggleLike(match)

  // Every sport but "other" now gets the "Agon redesign" canvas's rebuilt
  // card body (see `RedesignedSportCard`) — football and cricket first, then
  // netball/tennis/badminton/squash/table_tennis per James's follow-up ask
  // ("we've only done 2 sports so far, let's do the rest"). "other" has no
  // mock and no natural sport family to borrow from, so it keeps the
  // pre-existing generic header/score layout below.
  const isRedesignedSport = match.match_type !== 'other'
  const isLiveShadow = isRedesignedSport && isCurrentlyLive
  // Blue accent for a scheduled tile, per the "Agon redesign" canvas's
  // scheduled-tile mocks (see `Tiles.dc.html`) — distinct from live's red and
  // finished's plain border. Within the hour of kickoff, the canvas's
  // "Scheduled variant B" switches the same accent to amber instead (the
  // "starting soon" countdown tile — see `ScheduledPill`/`ScheduledInfoRow` in
  // `RedesignedSportCard`).
  const isScheduledMatch = isRedesignedSport && match.status === 'scheduled'
  const isScheduledSoon = isScheduledMatch && isStartingSoon(match.starts_at)

  return (
    <div
      className={cn(
        'overflow-hidden rounded-2xl border bg-card text-card-foreground',
        className,
      )}
      style={
        isLiveShadow
          ? { boxShadow: 'inset 0 3px 0 0 var(--destructive)' }
          : isScheduledSoon
            ? { boxShadow: 'inset 0 3px 0 0 var(--warning)' }
            : isScheduledMatch
              ? { boxShadow: 'inset 0 3px 0 0 var(--primary)' }
              : undefined
      }
      {...props}
    >
      {match.tournament && <TournamentStrip tournament={match.tournament} />}
      {isRedesignedSport ? (
        match.match_type === 'football' ? (
          <FootballFeedCardBody
            match={orderedMatch}
            sideA={sideA}
            sideB={sideB}
            nameA={nameA}
            nameB={nameB}
            isLive={isCurrentlyLive}
            liveState={footballState}
            finishedHeadline={headline}
            finishedGoals={finishedFootballGoals}
            finishedPlayers={finishedFootballScorePlayers}
            finishedPeriodTimes={finishedFootballPeriodTimes}
            aWon={aWon}
            bWon={bWon}
            startsAt={match.starts_at}
            onOpen={onOpen}
          />
        ) : match.match_type === 'cricket' ? (
          <CricketFeedCardBody
            match={orderedMatch}
            sideA={sideA}
            sideB={sideB}
            nameA={nameA}
            nameB={nameB}
            isLive={isCurrentlyLive}
            liveState={cricketState}
            finishedScore={!isCurrentlyLive ? cricketScore : null}
            aWon={aWon}
            bWon={bWon}
            description={cricketDescription}
            startsAt={match.starts_at}
            onOpen={onOpen}
          />
        ) : match.match_type === 'netball' ? (
          <NetballFeedCardBody
            match={orderedMatch}
            sideA={sideA}
            sideB={sideB}
            nameA={nameA}
            nameB={nameB}
            isLive={isCurrentlyLive}
            liveState={netballState}
            finishedHeadline={headline}
            finishedGoals={finishedNetballGoals}
            finishedPlayers={finishedNetballScorePlayers}
            finishedPeriodTimes={finishedNetballPeriodTimes}
            aWon={aWon}
            bWon={bWon}
            startsAt={match.starts_at}
            onOpen={onOpen}
          />
        ) : racket && !racketAsPills ? (
          <TennisFeedCardBody
            match={orderedMatch}
            sideA={sideA}
            sideB={sideB}
            nameA={nameA}
            nameB={nameB}
            sport={match.match_type}
            unit={racketFormat(racket, match.format).games_per_set ? 'set' : 'game'}
            sets={racketSets}
            decided={decidedSets(racketScore)}
            aWon={aWon}
            bWon={bWon}
            isLive={isCurrentlyLive}
            live={racketScore ? racketLiveExtras(racketScore, sideA?.id, sideB?.id, match.format) : undefined}
            startsAt={match.starts_at}
            onOpen={onOpen}
          />
        ) : racket ? (
          <SquashFeedCardBody
            match={orderedMatch}
            sideA={sideA}
            sideB={sideB}
            nameA={nameA}
            nameB={nameB}
            sport={match.match_type}
            sets={racketSets}
            decided={decidedSets(racketScore)}
            headline={
              singleGame && isCurrentlyLive
                ? liveGameLabels(racketFormat(racket, match.format), singleGame, sideA?.id, sideB?.id)
                : racketScore
                  ? matchHeadline(match, racketScore)
                  : {}
            }
            singleGame={!!singleGame}
            aWon={aWon}
            bWon={bWon}
            isLive={isCurrentlyLive}
            startsAt={match.starts_at}
            onOpen={onOpen}
          />
        ) : null
      ) : (
        <>
          {/* Header: the cricket state-of-game line when there is one, else the
              usual "who beat who" + when + sport. */}
          <button
            type="button"
            onClick={onOpen}
            className="flex w-full items-start justify-between gap-3 p-3.5 text-left"
          >
            <p className="text-sm leading-snug">
              {cricketDescription ? (
                <span>{cricketDescription}</span>
              ) : (
                <>
                  <span className={cn(!!scoreInfo?.winnerSideId && 'font-medium')}>{winningTeamName}</span>
                  <span className="text-primary">
                    {' '}
                    {match.match_type !== 'cricket' && scoreInfo?.winnerSideId ? 'beat' : 'vs'}{' '}
                  </span>
                  <span>{losingTeamName}</span>
                </>
              )}
              <span className="text-muted-foreground" title={scheduledDateTime(match.starts_at)}>
                {' '}
                · {relativeTime(match.starts_at)}
              </span>
            </p>
            <div className="flex shrink-0 flex-col items-end gap-1.5">
              <SportBadge sport={match.match_type} />
            </div>
          </button>

          {/* Title + description — clickable, same as the header/score blocks above. */}
          {(match.name || match.description) && (
        <button type="button" onClick={onOpen} className="block w-full px-3.5 pb-3 text-left">
          {match.name && <p className="font-medium leading-snug">{match.name}</p>}
          {match.description && (
            <p className="mt-0.5 text-sm text-muted-foreground">
              {match.description}
            </p>
          )}
        </button>
      )}

      {/* Score block — a live-scored match shows the mini-ticker instead of
          the usual confirmed/pending result; a finished cricket match with
          per-innings detail gets its own tile too. */}
      {footballState ? (
        <div className="mx-3.5 mb-3">
          <button type="button" onClick={onOpen} className="block w-full text-left">
            <LiveMatchBlock match={orderedMatch} state={footballState} />
          </button>
        </div>
      ) : netballState ? (
        <div className="mx-3.5 mb-3">
          <button type="button" onClick={onOpen} className="block w-full text-left">
            <NetballMatchBlock match={orderedMatch} state={netballState} />
          </button>
        </div>
      ) : cricketState ? (
        <div className="mx-3.5 mb-3">
          <button type="button" onClick={onOpen} className="block w-full text-left">
            <CricketMatchBlock match={orderedMatch} state={cricketState} showDescription={false} />
          </button>
        </div>
      ) : cricketScore ? (
        <div className="mx-3.5 mb-3">
          <button type="button" onClick={onOpen} className="block w-full text-left">
            <CricketScoreBlock match={orderedMatch} score={cricketScore} showDescription={false} />
          </button>
        </div>
      ) : (
        (scoreInfo || match.status === 'scheduled') && (
          <div className="mx-3.5 mb-3">
            <button
              type="button"
              onClick={onOpen}
              className="block w-full rounded-lg bg-muted/50 px-3.5 py-3 text-left"
            >
              <div className="flex items-center justify-between">
                <div className="flex min-w-0 flex-1 items-center gap-2">
                  {showsPlayerPictures(sideA) ? (
                    <SidePlayers side={sideA} size={28} />
                  ) : (
                    <Avatar name={nameA} imageUrl={sideA?.team_logo?.image_url} size="md" ring={aWon ? 'winner' : 'none'} />
                  )}
                  <div className="min-w-0">
                    <span className="block truncate text-xs font-medium">{nameA}</span>
                    {sideTeamHint(sideA) && (
                      <span className="block truncate text-[9px] text-muted-foreground">{sideTeamHint(sideA)}</span>
                    )}
                    {!scoreInfo && (
                      <span className="block truncate text-[9px] text-muted-foreground">
                        {sidePlayerCountLabel(sideA)}
                      </span>
                    )}
                  </div>
                </div>
                {scoreInfo ? (
                  <div className="px-3 text-center">
                    <div className="text-2xl font-medium leading-none tracking-tight">
                      {headline[sideA?.id ?? ''] ?? 0}
                      <span className="text-muted-foreground">–</span>
                      {headline[sideB?.id ?? ''] ?? 0}
                    </div>
                    <div className="mt-0.5 text-[9px] uppercase tracking-widest text-muted-foreground">
                      {headlineLabel(scoreInfo.score)}
                    </div>
                  </div>
                ) : (
                  <div className="shrink-0 px-3 text-center text-xs text-muted-foreground">vs</div>
                )}
                <div className="flex min-w-0 flex-1 flex-row-reverse items-center gap-2 text-right">
                  {showsPlayerPictures(sideB) ? (
                    <SidePlayers side={sideB} size={28} />
                  ) : (
                    <Avatar name={nameB} imageUrl={sideB?.team_logo?.image_url} size="md" ring={bWon ? 'winner' : 'none'} />
                  )}
                  <div className="min-w-0">
                    <span className="block truncate text-xs font-medium">{nameB}</span>
                    {sideTeamHint(sideB) && (
                      <span className="block truncate text-[9px] text-muted-foreground">{sideTeamHint(sideB)}</span>
                    )}
                    {!scoreInfo && (
                      <span className="block truncate text-[9px] text-muted-foreground">
                        {sidePlayerCountLabel(sideB)}
                      </span>
                    )}
                  </div>
                </div>
              </div>
              {sets.length > 0 && (
                <div className="mt-2 border-t pt-2 text-center text-[11px] text-muted-foreground">
                  {sets.map((s, i) => (
                    <span key={i}>
                      {i > 0 && <span className="mx-1.5 text-border">·</span>}
                      Set {i + 1} <span className="font-medium text-foreground">{s}</span>
                    </span>
                  ))}
                </div>
              )}
              {finishedFootballGoals && (
                <FootballScorersBySide
                  goals={finishedFootballGoals}
                  match={orderedMatch}
                  players={finishedFootballScorePlayers}
                  periodTimes={finishedFootballPeriodTimes}
                  sideA={sideA}
                  sideB={sideB}
                  className="mt-2.5 text-[11px]"
                />
              )}
              {finishedNetballGoals && (
                <NetballScorersBySide
                  goals={finishedNetballGoals}
                  match={orderedMatch}
                  players={finishedNetballScorePlayers}
                  periodTimes={finishedNetballPeriodTimes}
                  sideA={sideA}
                  sideB={sideB}
                  className="mt-2.5 text-[11px]"
                />
              )}
            </button>
          </div>
        )
      )}
        </>
      )}

      {/* "You follow Sofia, Raj +1" — who among the match's participants the
          viewer follows. Only a feed card's `FeedMatch` carries this (a
          per-viewer fan-out concept); `Match`/`SearchMatch` don't. */}
      {'known_participants' in match && (
        <KnownPlayersRow
          participants={match.known_participants}
          count={match.known_participants_count}
          className="mx-3.5 mb-3 rounded-lg bg-muted/50 px-3.5 py-2.5"
        />
      )}

      {/* Header photo, when the match has one. The gap above comes from the
          preceding block's own bottom margin (score box / title), so this
          only needs to provide the gap below itself. */}
      {match.header_photos.length > 0 && (
        <div className="px-3.5 pb-3">
          <MatchHeaderCarousel photos={match.header_photos} />
        </div>
      )}

      {/* Respond to a pending invite first; only once joined does the score
          confirm/dispute prompt apply — the two are mutually exclusive. */}
      {myPendingInvitation(match, currentUserId) ? (
        <div className="px-3.5 pb-2.5">
          <InviteResponseBar match={match} currentUserId={currentUserId} />
        </div>
      ) : (
        match.pending_score && (
          <div className="px-3.5 pb-2.5">
            <ScoreConfirmationBar
              match={match}
              currentUserId={currentUserId}
              variant="card"
            />
          </div>
        )
      )}

      {/* Footer: kudos + comments + share. The redesigned sports match the
          mock exactly (a "Kudos" label, not a count; no lifecycle badge —
          the score confirmation prompt above already covers that state);
          the generic ("other" sport) layout keeps its original footer. */}
      {isRedesignedSport ? (
        <div className="flex items-center gap-1 border-t px-2 py-1 text-muted-foreground">
          <button
            type="button"
            onClick={() => toggleLike.mutate(!i_liked)}
            aria-pressed={i_liked}
            aria-label={i_liked ? 'Remove kudos' : 'Give kudos'}
            className={cn(
              'flex h-11 items-center gap-1.5 rounded-full px-2.5 text-sm font-semibold transition-colors hover:text-primary',
              i_liked && 'text-primary',
            )}
          >
            <Flame className={cn('size-5', i_liked && 'fill-current')} />
            Kudos
          </button>
          <button
            type="button"
            onClick={onOpen}
            className="flex h-11 items-center gap-1.5 rounded-full px-2.5 text-sm font-semibold transition-colors hover:text-primary"
          >
            <MessageCircle className="size-5" />
            {comment_count}
          </button>
          <span className="flex-grow" />
          <ShareMatchButton match={match} />
        </div>
      ) : (
        <div className="flex items-center gap-4 border-t px-3.5 py-2.5 text-muted-foreground">
          <button
            type="button"
            onClick={() => toggleLike.mutate(!i_liked)}
            aria-pressed={i_liked}
            aria-label={i_liked ? 'Remove kudos' : 'Give kudos'}
            className={cn(
              'flex items-center gap-1.5 text-xs transition-colors hover:text-primary',
              i_liked && 'text-primary',
            )}
          >
            <Flame className={cn('size-3.5', i_liked && 'fill-current')} />{' '}
            {like_count}
          </button>
          <button
            type="button"
            onClick={onOpen}
            className="flex items-center gap-1.5 text-xs transition-colors hover:text-primary"
          >
            <MessageCircle className="size-3.5" /> {comment_count}
          </button>
          <ShareMatchButton match={match} />
          <StatusBadge status={matchBadgeStatus(match)} className="ml-auto" />
        </div>
      )}
    </div>
  )
}

/** A one-game match's live points, read as its format reads them (a game to 4
 *  points as 15, 30, 40). */
function liveGameLabels(
  format: Parameters<typeof gamePointLabel>[2],
  points: Record<string, number>,
  sideA = '',
  sideB = '',
): Record<string, string> {
  const [a, b] = [points[sideA] ?? 0, points[sideB] ?? 0]
  return { [sideA]: gamePointLabel(a, b, format), [sideB]: gamePointLabel(b, a, format) }
}
