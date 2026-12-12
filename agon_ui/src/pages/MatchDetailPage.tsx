import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from 'react-router-dom'
import {
  CalendarPlus,
  ChevronLeft,
  Link2,
  MailOpen,
  MoreHorizontal,
  Navigation,
  Pencil,
  Radio,
  Video,
  Repeat,
  Share,
  Trophy,
  UserPlus,
} from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { cn } from '@/lib/utils'
import { scheduledDateTime } from '@/lib/datetime'
import { directionsUrl } from '@/lib/location'
import { MatchLocation } from '@/components/agon/MatchLocation'
import { MatchVideoCard } from '@/components/agon/MatchVideoCard'
import { addMatchToCalendar } from '@/lib/calendar'
import { Button } from '@/components/ui/button'
import { WaitlistSection } from '@/components/agon/WaitlistSection'
import { MatchHeaderCarousel } from '@/components/agon/MatchHeaderCarousel'
import { RankedBadge } from '@/components/agon/RankedBadge'
import { EloBadge } from '@/components/agon/StatusBadge'
import { ScoreConfirmationBar } from '@/components/agon/ScoreConfirmationBar'
import { useLiveEvents } from '@/hooks/useLiveScore'
import { useMatchScore } from '@/hooks/useMatchScore'
import { useIsDesktop } from '@/hooks/useMediaQuery'
import {
  footballScoreFrom,
  footballEventSourceFromScore,
  currentMinute,
  liveClockLabel,
} from '@/lib/liveScore'
import { netballScoreFrom, netballEventSourceFromScore } from '@/lib/netballScore'
import { cricketInningsFor, cricketScoreFrom, inningsDeliveriesFromEvents } from '@/lib/cricketScore'
import { useCurrentUserId } from '@/hooks/useCurrentUserId'
import {
  displayScore,
  headlineBySide,
} from '@/lib/score'
import {
  canManageMatch,
  isMatchOwner,
  isParticipant,
  memberAvatarUrl,
  memberName,
  myPendingInvitation,
  mySideAdminSideId,
  mySideId,
  orderSidesForViewer,
  sideDisplayName,
  withInvitationStatus,
} from '@/lib/members'
import { respondToInvitation } from '@/lib/invitations'
import { useMatchQuery } from '@/hooks/useMatch'
import { MatchFormatCard } from '@/components/agon/MatchFormatCard'
import { MatchJoinSettingsEditor } from '@/components/agon/MatchJoinSettingsEditor'
import { MatchOpenJoinEditor } from '@/components/agon/MatchOpenJoinEditor'
import { JoinRequestsCard } from '@/components/agon/JoinRequestsCard'
import { MatchJoinLinksDialog } from '@/components/agon/MatchJoinLinksDialog'
import { TeamJoinBanner } from '@/components/agon/TeamJoinBanner'
import { JoinLinkBanner } from '@/components/agon/JoinLinkBanner'
import { OpenJoinAction } from '@/components/agon/OpenJoinAction'
import { openJoinEligible } from '@/lib/openJoin'
import { MatchResultEditor } from '@/components/agon/MatchResultEditor'
import { MatchRosterEditor } from '@/components/agon/MatchRosterEditor'
import { InvitePlayers } from '@/components/agon/InvitePlayers'
import { SideAdminsEditor } from '@/components/agon/SideAdminsEditor'
import { MatchComments } from '@/components/agon/MatchComments'
import { useToggleLike } from '@/hooks/useToggleLike'
import { InvitationResponseDialog } from '@/components/agon/InvitationResponseDialog'
import { ScheduledMatchInvite } from '@/components/agon/invite/ScheduledMatchInvite'
import { InvitePromptDialog } from '@/components/agon/InvitePromptDialog'
import { useInvitePrompt } from '@/hooks/useInvitePrompt'
import { cricketFormat, footballFormat, netballFormat } from '@/lib/matchFormat'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { Sheet, SheetContent, SheetHeader, SheetTitle } from '@/components/ui/sheet'
import {
  AddEventButton,
  CommentsPreviewCard,
  FootballHeroCard,
  FootballPlayersTab,
  FootballScoreStrip,
  FootballTimeline,
  GoalsAssistsCard,
  KudosButton,
  MatchActionBar,
  PersonAvatar,
  MatchRulesRow,
  ScoreFlowCard,
  SideDisc,
  WhoPlayedCard,
  MatchTabBar,
  YourGameCard,
  primaryActionClass,
  type PlayersLayout,
} from '@/components/agon/football/FootballMatchView'
import {
  AtTheCreaseCard,
  CricketHeroCard,
  CricketPlayersTab,
  CricketScoreStrip,
  CricketScorecardTab,
  CricketTimeline,
  RunsOverTimeCard,
} from '@/components/agon/cricket/CricketMatchView'
import { CRICKET_TABS, cricketRulesSummary } from '@/components/agon/cricket/cricketMeta'
import {
  NetballPlayersTab,
  NetballScoreFlowCard,
  NetballTimeline,
  QuarterScoresCard,
  TopScorersCard,
} from '@/components/agon/netball/NetballMatchView'
import { netballLiveLabel, netballRulesSummary } from '@/components/agon/netball/netballMeta'
import { RosterTab, SetsCard } from '@/components/agon/sets/SetsMatchView'
import { singlesPlayers } from '@/components/agon/sets/singles'

type Match = components['schemas']['Match']
type MatchSide = components['schemas']['MatchSide']

/** Display label for a side: `sideDisplayName`, or a neutral fallback for
 *  the unlikely case it has nothing to show. */
function sideName(side: MatchSide | undefined, fallback: string): string {
  return sideDisplayName(side) ?? fallback
}


type MatchTab = 'summary' | 'scorecard' | 'timeline' | 'players'
const BASIC_TABS: { id: MatchTab; label: string }[] = [
  { id: 'summary', label: 'Summary' },
  { id: 'players', label: 'Players' },
]
const FOOTBALL_TABS: { id: MatchTab; label: string }[] = [
  { id: 'summary', label: 'Summary' },
  { id: 'timeline', label: 'Timeline' },
  { id: 'players', label: 'Players' },
]


/** Full match view: score (with confirm/dispute when pending), sides + rosters.
 *  Participants get inline editing of details/result, plus invite and cancel. */
/** "2 × 40min · extra time · penalties" — the football "Match rules" row. */
function footballRulesSummary(match: Match): string {
  const fmt = footballFormat(match.format)
  const parts = [`${fmt.num_halves} × ${fmt.half_length_minutes} min`]
  if (fmt.extra_time) parts.push('extra time')
  if (fmt.penalties) parts.push('penalties')
  return parts.join(' · ')
}

/** Native share sheet, else copy the link (else show it to copy by hand). */
async function shareMatch(match: Match) {
  const url = `${window.location.origin}/matches/${match.id}`
  if (navigator.share) {
    try {
      await navigator.share({ title: match.name, url })
      return
    } catch {
      // Dismissed or failed; fall through to copying.
    }
  }
  try {
    await navigator.clipboard.writeText(url)
  } catch {
    window.prompt('Copy this match link:', url)
  }
}

export function MatchDetailPage() {
  const { matchId } = useParams()
  const navigate = useNavigate()
  const currentUserId = useCurrentUserId()

  const query = useMatchQuery(matchId)

  if (query.isLoading) {
    return (
      <div className="mx-auto max-w-xl">
        <div className="h-64 animate-pulse rounded-2xl border bg-card" aria-hidden />
      </div>
    )
  }

  if (query.isError || !query.data) {
    return (
      <div className="py-16 text-center">
        <p className="mb-4 text-muted-foreground">Couldn't load this match.</p>
        <Button variant="outline" onClick={() => query.refetch()}>
          Retry
        </Button>
      </div>
    )
  }

  return (
    <MatchDetail
      match={query.data}
      currentUserId={currentUserId}
      onBack={() => navigate(-1)}
    />
  )
}

/** The loaded match view. Split out so editing state can use hooks without the
 *  loading/error guards sitting above them (hooks can't be conditional). */
function MatchDetail({
  match,
  currentUserId,
  onBack,
}: {
  match: Match
  currentUserId?: string
  onBack: () => void
}) {
  const [editingResult, setEditingResult] = useState(false)
  const [editingRoster, setEditingRoster] = useState(false)
  const [inviting, setInviting] = useState(false)
  // The tab bar: Summary/Timeline/Players for football and netball, cricket
  // adds Scorecard, and sports without live scoring get Summary/Players.
  const [matchTab, setMatchTab] = useState<MatchTab>('summary')
  const [commentsOpen, setCommentsOpen] = useState(false)
  const [rulesOpen, setRulesOpen] = useState(false)
  const toggleLike = useToggleLike(match)
  const isDesktop = useIsDesktop()
  const navigate = useNavigate()

  // Owner or admin only, mirroring the server's `caller_is_match_admin` — an
  // ordinary player is read-only on the match itself; `LeaveMatch` below is
  // the one action left to them.
  const canEdit = canManageMatch(match, currentUserId)
  // Narrower than `canEdit`: configure ringer settings/invite for just this
  // one side, if the viewer holds `side_admin` on it — see
  // `mySideAdminSideId`'s doc comment.
  const sideAdminSideId = canEdit ? undefined : mySideAdminSideId(match, currentUserId)
  const iAmOwner = isMatchOwner(match, currentUserId)
  const iAmParticipant = isParticipant(match, currentUserId)
  const cancelled = match.status === 'cancelled'
  // Mirrors the server's `DELETE /matches/:match_id` guard: deletable only
  // while every roster row is the caller's own (nobody else playing, invited,
  // or waiting on an invite) — otherwise it can only be cancelled.
  const hasOtherPlayers = match.players.some(
    (p) => !(p.member.type === 'User' && p.member.user_id === currentUserId),
  )
  const isLiveSport =
    match.match_type === 'football' || match.match_type === 'cricket' || match.match_type === 'netball'

  // The viewer's own side, when they're playing, reads first in the
  // calendar entry's "A vs B" — mirrors the feed card (`MatchCard`). The page
  // itself keeps the stored side order so each side's kit colour is stable.
  const myMatchSideId = mySideId(match, currentUserId)
  const orderedSides = orderSidesForViewer(match.sides, myMatchSideId)
  const [sideA, sideB] = orderedSides
  const nameA = sideName(sideA, 'Side A')
  const nameB = sideName(sideB, 'Side B')
  const scoreInfo = displayScore(match)
  const headline = scoreInfo ? headlineBySide(scoreInfo.score) : {}

  // Live, in-progress score only — a completed match reads its scorecard
  // straight off `confirmed_score`/`pending_score` instead (see
  // `footballEventSource`/`cricketInnings` below), which carries the same
  // goals/cards/subs (football) or batting/bowling/extras (cricket) a
  // live-scored or manually-entered result produces — it's the same `Score`
  // shape either way. Takes over the score block below (and the entry
  // button becomes "Continue scoring") while a match is actually in
  // progress — see `footballState`/`cricketState`.
  const scoreQuery = useMatchScore(match.id, {
    enabled: isLiveSport && match.status === 'in_progress',
    refetchInterval: match.status === 'in_progress' ? 15000 : undefined,
  })
  const isCurrentlyLive = isLiveSport && match.status === 'in_progress'
  const footballState = isCurrentlyLive ? footballScoreFrom(scoreQuery.data) : null
  const cricketState = isCurrentlyLive ? cricketScoreFrom(scoreQuery.data) : null
  const netballState = isCurrentlyLive ? netballScoreFrom(scoreQuery.data) : null
  const hasLiveState = !!footballState || !!cricketState || !!netballState
  // Same "live while in progress, else confirmed/pending" source as
  // `cricketScoreInnings` below — the hero card and the score's resolved
  // player names.
  const cricketScore = cricketScoreFrom(isCurrentlyLive ? scoreQuery.data : scoreInfo?.score)
  // The timeline's events: the live running score while the
  // match is in progress, else straight off the confirmed/pending score —
  // stays visible once the match is completed, unlike `footballState` above.
  const footballEventSource = footballEventSourceFromScore(
    isCurrentlyLive ? scoreQuery.data : scoreInfo?.score,
  )
  const netballEventSource = netballEventSourceFromScore(
    isCurrentlyLive ? scoreQuery.data : scoreInfo?.score,
  )
  // Quarter-by-quarter breakdown reads the same way regardless of which of
  // netball's two live-scoring methods produced the score — shown even for a
  // quarter-only-scored match with no goal-by-goal detail at all.
  const netballQuarterScore = isCurrentlyLive ? netballState : netballScoreFrom(scoreInfo?.score ?? null)
  // Football's and netball's setup screens also gate starting the clock;
  // cricket has no equivalent preferences step, so it goes straight into
  // scoring. Netball's "which live-scoring method" choice lives inline on
  // its own live page instead of a separate setup route (see
  // `NetballLiveScoringPage`).
  const liveEntryPath =
    match.match_type === 'cricket' || match.match_type === 'netball'
      ? `/matches/${match.id}/live`
      : `/matches/${match.id}/live/setup`

  // Each cricket innings' deliveries, folded in from the raw live event log
  // by matching innings order, for the run-rate graph — the score's own
  // `recent_deliveries` is bounded to the current innings' last 18 balls,
  // not the full match, so the graph needs the raw log instead. The event
  // log has no size ceiling and stays fully readable regardless of match
  // status, so it's fetched here independently of `scoreQuery`.
  const liveEvents = useLiveEvents(match.id, { enabled: match.match_type === 'cricket' })
  const cricketScoreInnings = cricketInningsFor(isCurrentlyLive ? scoreQuery.data : scoreInfo?.score)
  const liveInningsDeliveries = liveEvents.data ? inningsDeliveriesFromEvents(liveEvents.data) : undefined
  const cricketInnings = cricketScoreInnings?.map((inn, i) => ({
    ...inn,
    deliveries: liveInningsDeliveries?.[i]?.deliveries ?? [],
  }))

  const isCricket = match.match_type === 'cricket'
  const isNetball = match.match_type === 'netball'
  const cricketFmt = cricketFormat(match.format)
  const matchView: 'finished' | 'live' | 'scheduled' | 'cancelled' = cancelled
    ? 'cancelled'
    : footballState || cricketState || netballState || match.status === 'in_progress'
      ? 'live'
      : scoreInfo
        ? 'finished'
        : 'scheduled'
  // The redesigned pre-match/RSVP view (`Invite.dc.html`) takes over the whole
  // page instead of the hero-card summary for every sport, football included
  // — the hero card's "vs" + "N going" caption is a fallback for the live/
  // finished states, not a substitute for the full RSVP screen.
  const isScheduledInvite = matchView === 'scheduled'
  // Football keeps the sides in their stored order (not viewer-first) so each
  // side's kit colour stays the same for everyone looking at the match.
  const [kitSideA, kitSideB] = match.sides
  // Goals for the hero card: football's or netball's live tally, else the result.
  const liveTally = footballState?.score ?? netballState?.score
  const footballGoalsA = (liveTally ?? headline)[kitSideA?.id ?? ''] ?? 0
  const footballGoalsB = (liveTally ?? headline)[kitSideB?.id ?? ''] ?? 0
  // Sports without live scoring (racket sports, other) have just a result:
  // sets or points, entered by hand.
  const singles = singlesPlayers(match)
  const setsResult = (() => {
    if (!scoreInfo || scoreInfo.score.type !== 'Sets' || !kitSideA || !kitSideB) return undefined
    const a = headline[kitSideA.id] ?? 0
    const b = headline[kitSideB.id] ?? 0
    if (a === b) return 'Level on sets'
    const [w, hi, lo] = a > b ? [kitSideA, a, b] : [kitSideB, b, a]
    return `${sideName(w, 'Winner')} won ${hi}–${lo}`
  })()
  const sideResults: Record<string, string> | undefined =
    scoreInfo && kitSideA && kitSideB
      ? footballGoalsA === footballGoalsB
        ? { [kitSideA.id]: 'Drew', [kitSideB.id]: 'Drew' }
        : footballGoalsA > footballGoalsB
          ? { [kitSideA.id]: 'Won', [kitSideB.id]: 'Lost' }
          : { [kitSideA.id]: 'Lost', [kitSideB.id]: 'Won' }
      : undefined
  const myPlayer = match.players.find((p) => p.member.type === 'User' && p.member.user_id === currentUserId)
  // Only the viewer's own side, and only when it's team-linked — shown next
  // to the match title. An unassigned viewer, or a side with no team, means
  // there's nothing meaningful to show there, so the row falls back to just
  // the date/time.
  const mySide = match.sides.find((s) => s.id === myMatchSideId)
  const metaTeamSide = mySide?.team_name ? mySide : undefined

  const moreMenu = (variant: 'overlay' | 'plain' | 'outlined') => (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label="More options"
          className={cn(
            'flex size-11 items-center justify-center rounded-full',
            variant === 'overlay'
              ? 'bg-card/95 text-foreground'
              : variant === 'outlined'
                ? 'border border-edge bg-card text-foreground hover:bg-muted'
                : 'text-foreground hover:bg-muted',
          )}
        >
          <MoreHorizontal className="size-[22px]" />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-52">
        <DropdownMenuItem
          onSelect={() => addMatchToCalendar(match, { title: match.name, description: `${nameA} vs ${nameB}` })}
        >
          <CalendarPlus className="size-4" /> Add to calendar
        </DropdownMenuItem>
        {matchView === 'finished' && directionsUrl(match.location) && (
          <DropdownMenuItem asChild>
            <a href={directionsUrl(match.location)} target="_blank" rel="noreferrer">
              <Navigation className="size-4" /> Get directions
            </a>
          </DropdownMenuItem>
        )}
        {canEdit && !cancelled && (
          <DropdownMenuItem onSelect={() => navigate(`/matches/${match.id}/edit`)}>
            <Pencil className="size-4" /> Edit match details
          </DropdownMenuItem>
        )}
        {canEdit && isLiveSport && !cancelled && match.status !== 'completed' && (
          <DropdownMenuItem onSelect={() => navigate(liveEntryPath)}>
            <Radio className="size-4" /> {hasLiveState ? 'Continue scoring' : 'Score live'}
          </DropdownMenuItem>
        )}
        {canEdit && !cancelled && match.status !== 'completed' && (
          <DropdownMenuItem onSelect={() => navigate(`/matches/${match.id}/record`)}>
            <Video className="size-4" /> Record video
          </DropdownMenuItem>
        )}
        {canEdit && !cancelled && !hasLiveState && (
          <DropdownMenuItem
            onSelect={() => {
              setMatchTab('summary')
              setEditingResult(true)
            }}
          >
            <Pencil className="size-4" /> {scoreInfo ? 'Edit result' : 'Add result'}
          </DropdownMenuItem>
        )}
        {canEdit && !cancelled && (
          <DropdownMenuItem
            onSelect={() => {
              setMatchTab('players')
              setEditingRoster(true)
            }}
          >
            <UserPlus className="size-4" /> Edit roster
          </DropdownMenuItem>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )

  // Roster admin under every redesigned Players tab.
  const canInvite = canEdit || sideAdminSideId != null
  const playersFooter = (
    <>
      {canInvite && !cancelled && (
        <div className="flex flex-wrap gap-2">
          {canEdit && (
            <Button variant="outline" className="gap-1.5 rounded-full" onClick={() => setEditingRoster(true)}>
              <Pencil className="size-4" /> Edit roster
            </Button>
          )}
          {!inviting && (
            <Button variant="outline" className="gap-1.5 rounded-full" onClick={() => setInviting(true)}>
              <UserPlus className="size-4" /> Invite players
            </Button>
          )}
          {canEdit && (
            <MatchJoinLinksDialog match={match}>
              <Button variant="outline" className="gap-1.5 rounded-full">
                <Link2 className="size-4" /> Join links
              </Button>
            </MatchJoinLinksDialog>
          )}
        </div>
      )}
      {canInvite && !cancelled && inviting && (
        <InvitePlayers
          match={match}
          onDone={() => setInviting(false)}
          restrictedSideId={canEdit ? undefined : sideAdminSideId}
        />
      )}
      {!cancelled && (
        <WaitlistSection match={match} currentUserId={currentUserId} canManage={canEdit} />
      )}
    </>
  )

  if (isScheduledInvite) {
    return (
      <div className="mx-auto -mb-28 flex min-h-[calc(100dvh_-_6rem)] max-w-xl flex-col gap-4 md:mb-0 md:min-h-0 xl:max-w-[1040px]">
        <ScheduledMatchInvite
          match={match}
          currentUserId={currentUserId}
          canEdit={canEdit}
          onBack={onBack}
          onShare={() => shareMatch(match)}
          onEdit={() => navigate(`/matches/${match.id}/edit`)}
        />
      </div>
    )
  }

  const titleBlock = (
    <div className={cn('flex flex-col px-1', match.header_photos.length > 0 ? 'gap-1.5 pt-1' : 'gap-2')}>
      <div className="flex items-center gap-2.5">
        {matchView === 'live' ? (
          <span className="flex h-6 items-center gap-1.5 rounded-full bg-destructive px-[9px] text-[11px] font-bold tracking-[0.6px] text-destructive-foreground">
            <span className="size-1.5 rounded-full bg-destructive-foreground" />
            LIVE
          </span>
        ) : (
          metaTeamSide && (
            <SideDisc side={metaTeamSide} index={match.sides.indexOf(metaTeamSide)} size={32} />
          )
        )}
        <span className="truncate text-sm text-muted-foreground">
          {metaTeamSide ? `${metaTeamSide.team_name} · ` : ''}
          {scheduledDateTime(match.starts_at)}
        </span>
        {/* The board puts a "Rating change" card further down with one row
            per player. That still isn't here, and deliberately: only the
            viewer's own movement is served, because a participant still in
            placements would otherwise have theirs read off somebody else's
            screen. What the payload can answer is this pair — whether the
            result counts, and what it did to you.

            The delta is absent, not zero, whenever there is nothing to show:
            a friendly, a match you didn't play, one not rated yet, or your
            own rating on this ladder still being in placements. */}
        {match.ranked && <RankedBadge />}
        {typeof match.viewer_rating_delta === 'number' && (
          <EloBadge delta={match.viewer_rating_delta} />
        )}
      </div>
      <h1 className="font-display text-[30px] leading-tight font-extrabold tracking-[-0.4px]">{match.name}</h1>
      {match.series_id && (
        <Link
          to={`/match-series/${match.series_id}`}
          className="inline-flex w-fit items-center gap-1.5 text-xs font-semibold text-muted-foreground hover:text-foreground"
        >
          <Repeat className="size-3.5" />
          Part of a recurring series
        </Link>
      )}
      {match.tournament && (
        <Link
          to={`/tournaments/${match.tournament.tournament_id}`}
          className="inline-flex w-fit items-center gap-1.5 text-xs font-semibold text-muted-foreground hover:text-foreground"
        >
          <Trophy className="size-3.5" />
          {match.tournament.tournament_name} · Round {match.tournament.round + 1}
        </Link>
      )}
      {match.location && (
        <MatchLocation location={match.location} showDirections={matchView !== 'finished'} className="mt-1" />
      )}
    </div>
  )
  const heroCard =
    isCricket && cricketScore && (matchView === 'live' || matchView === 'finished') ? (
      <CricketHeroCard match={match} score={cricketScore} format={cricketFmt} live={matchView === 'live'} />
    ) : (
      <FootballHeroCard
        match={match}
        goalsA={footballGoalsA}
        goalsB={footballGoalsB}
        state={!isLiveSport && matchView === 'live' ? (scoreInfo ? 'finished' : 'scheduled') : matchView}
        finishedLabel={isCricket ? 'Result' : isLiveSport ? undefined : 'Final'}
        resultText={setsResult}
        avatars={
          singles
            ? [
                <PersonAvatar key="a" name={memberName(singles[0].member)} imageUrl={memberAvatarUrl(singles[0].member)} size={44} />,
                <PersonAvatar key="b" name={memberName(singles[1].member)} imageUrl={memberAvatarUrl(singles[1].member)} size={44} />,
              ]
            : undefined
        }
        liveLabel={
          footballState ? liveClockLabel(footballState) : netballState ? netballLiveLabel(netballState) : 'Live'
        }
        kickoffLabel={`${match.match_type === 'football' ? 'Kick-off' : isNetball ? 'Centre pass' : 'Starts'} ${new Date(match.starts_at).toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })}`}
      />
    )
  const yourGameCard = match.match_type === 'football' &&
    myPlayer?.side_id &&
    footballEventSource &&
    (matchView === 'finished' || matchView === 'live') && (
      <YourGameCard match={match} me={myPlayer} detail={footballEventSource} />
    )
  // Invites, pending-score confirmation, join prompts and the result editor.
  const banners = (
    <>
      {myPendingInvitation(match, currentUserId) ? (
        <InviteBanner match={match} currentUserId={currentUserId} />
      ) : (
        match.pending_score && (
          <ScoreConfirmationBar match={match} currentUserId={currentUserId} variant="detail" />
        )
      )}
      {!cancelled && <TeamJoinBanner match={match} />}
      {!cancelled && matchView !== 'finished' && <JoinLinkBanner match={match} />}
      {editingResult && <MatchResultEditor match={match} onDone={() => setEditingResult(false)} />}
    </>
  )
  // The sport's summary cards, shared by the Summary tab and the desktop board.
  const statCards = (
    <>
      {isCricket && cricketState && <AtTheCreaseCard match={match} score={cricketState} />}
      {isCricket && cricketInnings && (
        <RunsOverTimeCard match={match} innings={cricketInnings} format={cricketFmt} live={matchView === 'live'} />
      )}
      {scoreInfo && !isLiveSport && <SetsCard match={match} score={scoreInfo.score} />}
      {isNetball && netballQuarterScore && (
        <QuarterScoresCard match={match} score={netballQuarterScore} live={matchView === 'live'} />
      )}
      {isNetball && netballEventSource && <TopScorersCard match={match} detail={netballEventSource} />}
      {isNetball && netballQuarterScore && (
        <NetballScoreFlowCard
          match={match}
          score={netballQuarterScore}
          format={netballFormat(match.format)}
          live={matchView === 'live'}
        />
      )}
      {match.match_type === 'football' && footballEventSource && <GoalsAssistsCard match={match} detail={footballEventSource} />}
      {match.match_type === 'football' && footballEventSource && (
        <ScoreFlowCard
          match={match}
          detail={footballEventSource}
          nowMinute={footballState ? (currentMinute(footballState) ?? undefined) : undefined}
        />
      )}
    </>
  )
  const commentsCard = (
    <CommentsPreviewCard
      match={match}
      viewerName={myPlayer ? memberName(myPlayer.member) : undefined}
      viewerAvatar={myPlayer ? memberAvatarUrl(myPlayer.member) : undefined}
      onOpen={() => setCommentsOpen(true)}
    />
  )
  const rulesCard =
    !isLiveSport ? null : rulesOpen ? (
      <MatchFormatCard match={match} canEdit={canEdit && !cancelled} />
    ) : (
      <MatchRulesRow
        summary={
          isCricket
            ? cricketRulesSummary(cricketFmt)
            : isNetball
              ? netballRulesSummary(netballFormat(match.format))
              : footballRulesSummary(match)
        }
        onClick={canEdit && !cancelled ? () => setRulesOpen(true) : undefined}
      />
    )
  const adminFooter = (
    <>
      {canEdit && !cancelled && <MatchJoinSettingsEditor match={match} canManage={canEdit} />}
      {(canEdit || sideAdminSideId != null) && !cancelled && (
        <MatchOpenJoinEditor match={match} canManage={canEdit} restrictedSideId={sideAdminSideId} />
      )}
      {canEdit && !cancelled && (
        <div className="rounded-xl border bg-card p-4">
          <p className="mb-2 text-sm font-medium">Side admins</p>
          <div className="flex flex-col divide-y">
            {match.sides.map((side, i) => (
              <div key={side.id}>
                <p className="pt-2 text-xs text-muted-foreground first:pt-0">
                  {sideDisplayName(side) ?? `Side ${i + 1}`}
                </p>
                <SideAdminsEditor match={match} side={side} />
              </div>
            ))}
          </div>
        </div>
      )}
      {canEdit && !cancelled && <JoinRequestsCard match={match} canManage={canEdit} />}
      {canEdit &&
        (hasOtherPlayers ? (
          !cancelled && <CancelMatch match={match} />
        ) : (
          <DeleteMatch match={match} />
        ))}
      {iAmParticipant && !cancelled && <LeaveMatch match={match} isOwner={iAmOwner} />}
    </>
  )
  const scorecardView = (columns = false) => (
    <CricketScorecardTab
      match={match}
      innings={cricketInnings ?? []}
      players={cricketScore?.players}
      format={cricketFmt}
      columns={columns}
    />
  )
  const timelineView =
    (isCricket ? (
      <CricketTimeline
        match={match}
        innings={cricketInnings ?? []}
        players={cricketScore?.players}
        format={cricketFmt}
        live={matchView === 'live'}
      />
    ) : isNetball ? (
      netballEventSource ? (
        <NetballTimeline
          match={match}
          detail={netballEventSource}
          currentUserId={currentUserId}
          finished={matchView === 'finished'}
        />
      ) : (
        <section className="rounded-[20px] border bg-card px-[18px] py-6 text-center text-sm text-muted-foreground">
          No goal-by-goal events were recorded for this match.
        </section>
      )
    ) : footballEventSource ? (
      <FootballTimeline
        match={match}
        detail={footballEventSource}
        currentUserId={currentUserId}
        finished={matchView === 'finished'}
      />
    ) : (
      <section className="rounded-[20px] border bg-card px-[18px] py-6 text-center text-sm text-muted-foreground">
        No events were recorded for this match.
      </section>
    ))
  const playersView = (layout: PlayersLayout = 'stack') =>
    (editingRoster ? (
      <MatchRosterEditor match={match} onDone={() => setEditingRoster(false)} />
    ) : !isLiveSport ? (
      <RosterTab match={match} currentUserId={currentUserId} result={sideResults} footer={playersFooter} layout={layout} canManage={canEdit} />
    ) : isNetball ? (
      <NetballPlayersTab
        match={match}
        detail={netballEventSource}
        currentUserId={currentUserId}
        scoreA={footballGoalsA}
        scoreB={footballGoalsB}
        finished={matchView === 'finished'}
        footer={playersFooter}
      layout={layout}
      canManage={canEdit}
      />
    ) : isCricket ? (
      <CricketPlayersTab
        match={match}
        innings={cricketScore?.innings ?? []}
        currentUserId={currentUserId}
        format={cricketFmt}
        finished={matchView === 'finished'}
        footer={playersFooter}
      layout={layout}
      canManage={canEdit}
      />
    ) : (
      <FootballPlayersTab
        match={match}
        detail={footballEventSource}
        currentUserId={currentUserId}
        goalsA={footballGoalsA}
        goalsB={footballGoalsB}
        finished={matchView === 'finished'}
        footer={playersFooter}
      layout={layout}
      canManage={canEdit}
      />
    ))
  const primaryAction =
    canEdit && !cancelled && !isLiveSport && !scoreInfo ? (
      <button
        type="button"
        className={primaryActionClass}
        onClick={() => {
          setMatchTab('summary')
          setEditingResult(true)
        }}
      >
        <Pencil className="size-5" /> Add result
      </button>
    ) : !cancelled && matchView !== 'finished' && openJoinEligible(match, currentUserId) ? (
      <OpenJoinAction match={match} />
    ) : !isLiveSport ? (
      <KudosButton liked={match.social.i_liked} onToggle={() => toggleLike.mutate(!match.social.i_liked)} />
    ) : canEdit && !cancelled && !isCricket && matchTab === 'timeline' && match.status === 'in_progress' ? (
      <AddEventButton to={liveEntryPath} />
    ) : canEdit && !cancelled && match.status === 'in_progress' ? (
      <Link to={liveEntryPath} className={primaryActionClass}>
        Update score
      </Link>
    ) : canEdit && !cancelled && match.status === 'scheduled' ? (
      <Link to={liveEntryPath} className={primaryActionClass}>
        <Radio className="size-5" /> Start scoring
      </Link>
    ) : (
      <KudosButton liked={match.social.i_liked} onToggle={() => toggleLike.mutate(!match.social.i_liked)} />
    )
  const commentsSheet = (
    <Sheet open={commentsOpen} onOpenChange={setCommentsOpen}>
      <SheetContent
        side={isDesktop ? 'right' : 'bottom'}
        className={cn('overflow-y-auto bg-background p-4', isDesktop ? 'w-[420px] sm:max-w-[420px]' : 'max-h-[85vh] rounded-t-[20px]')}
      >
        <SheetHeader className="p-0">
          <SheetTitle className="font-display text-xl">Comments</SheetTitle>
        </SheetHeader>
        <MatchComments matchId={match.id} currentUserId={currentUserId} />
      </SheetContent>
    </Sheet>
  )

  if (isDesktop) {
    // The desktop board (`DesktopMatch.dc.html`, `DesktopMatchFootball.dc.html`):
    // no tabs. Summary cards on the left, the timeline and comments in a
    // 380px column on the right, then the scorecard and both squads side by
    // side underneath.
    return (
      <div className="mx-auto flex max-w-[1000px] flex-col gap-5">
        <div className="-mt-2 flex items-center gap-3">
          <button
            type="button"
            onClick={onBack}
            className="flex h-11 items-center gap-1.5 rounded-full pr-3.5 pl-2 text-[15px] font-semibold text-foreground hover:bg-muted"
          >
            <ChevronLeft className="size-5" strokeWidth={2.2} /> Back
          </button>
          <span className="flex-1" />
          <button
            type="button"
            aria-label="Share"
            onClick={() => shareMatch(match)}
            className="flex size-11 items-center justify-center rounded-full border border-edge bg-card text-foreground hover:bg-muted"
          >
            <Share className="size-[18px]" />
          </button>
          {moreMenu('outlined')}
          {/* The phone action bar's primary button, as a compact pill. */}
          <div className="flex [&_svg]:size-[18px] [&>*]:h-11 [&>*]:flex-none [&>*]:rounded-full [&>*]:px-5 [&>*]:text-[15px]">
            {primaryAction}
          </div>
        </div>

        {match.header_photos.length > 0 && (
          <div className="relative h-[300px] overflow-hidden rounded-[20px]">
            <MatchHeaderCarousel photos={match.header_photos} hero />
          </div>
        )}
        {titleBlock}

        <div className="grid grid-cols-[minmax(0,1fr)_380px] items-start gap-6">
          <div className="flex min-w-0 flex-col gap-4">
            {heroCard}
            {banners}
            {yourGameCard}
            {!editingRoster && isLiveSport && matchView === 'finished' && playersView('top')}
            {statCards}
            <MatchVideoCard matchId={match.id} canManage={canEdit} />
            {rulesCard}
            {adminFooter}
          </div>
          <div className="flex min-w-0 flex-col gap-4">
            {isLiveSport && (
              <>
                <div className="flex items-baseline justify-between px-1">
                  <h2 className="font-display text-[22px] font-bold">Timeline</h2>
                  {isCricket && <span className="text-sm text-muted-foreground">Ball by ball</span>}
                </div>
                {timelineView}
              </>
            )}
            {!isLiveSport && !singles && (
              <WhoPlayedCard match={match} title="Who played" onClick={() => setMatchTab('players')} />
            )}
            {commentsCard}
          </div>
        </div>

        {isCricket && (
          <section className="mt-2 flex flex-col gap-3.5">
            <h2 className="px-1 font-display text-[22px] font-bold">Scorecard</h2>
            {scorecardView(true)}
          </section>
        )}
        <section className="mt-2 flex flex-col gap-3.5">
          <h2 className="px-1 font-display text-[22px] font-bold">Players</h2>
          {playersView('columns')}
        </section>
        {commentsSheet}
      </div>
    )
  }

  return (
    <div className="mx-auto -mb-28 flex min-h-[calc(100dvh_-_6rem)] max-w-xl flex-col gap-4 md:mb-0 md:min-h-0">
      {/* Every sport follows the redesign mocks: `Match.dc.html` (photo
          hero, live cricket), `MatchFootball.dc.html` /
          `EventsFootball.dc.html` / `PlayersFootball.dc.html` and
          `EventsCricket.dc.html`; sports without mocks reuse the same
          pieces. Admin actions live in the ⋯ menu instead of crowding the
          page. */}
      {match.header_photos.length > 0 && matchTab === 'summary' ? (
        <div className="relative -mx-4 -mt-8 h-[250px] overflow-hidden md:mx-0 md:mt-0 md:rounded-[20px]">
          <MatchHeaderCarousel photos={match.header_photos} hero />
          <button
            type="button"
            onClick={onBack}
            aria-label="Back"
            className="absolute top-4 left-4 flex size-11 items-center justify-center rounded-full bg-card/95 text-foreground"
          >
            <ChevronLeft className="size-[22px]" strokeWidth={2.2} />
          </button>
          <div className="absolute top-4 right-4">{moreMenu('overlay')}</div>
        </div>
      ) : (
        <div className="-mx-2 -mt-5 flex items-center justify-between">
          <button
            type="button"
            onClick={onBack}
            aria-label="Back"
            className="flex size-11 items-center justify-center rounded-full text-foreground hover:bg-muted"
          >
            <ChevronLeft className="size-[22px]" strokeWidth={2.2} />
          </button>
          {moreMenu('plain')}
        </div>
      )}


      {matchTab === 'summary' ? (
        <>
          {titleBlock}
          {heroCard}
        </>
      ) : isCricket && cricketScore && (matchView === 'live' || matchView === 'finished') ? (
        <CricketScoreStrip match={match} score={cricketScore} live={matchView === 'live'} />
      ) : (
        <FootballScoreStrip
          match={match}
          goalsA={footballGoalsA}
          goalsB={footballGoalsB}
          hasScore={matchView === 'finished' || matchView === 'live'}
        />
      )}

      <MatchTabBar tabs={isCricket ? CRICKET_TABS : isLiveSport ? FOOTBALL_TABS : BASIC_TABS} value={matchTab} onChange={setMatchTab} />

      {matchTab === 'summary' && (
        <>
          {banners}
          {yourGameCard}
          {statCards}
          {!singles && <WhoPlayedCard match={match} title="Who played" onClick={() => setMatchTab('players')} />}
          <MatchVideoCard matchId={match.id} canManage={canEdit} />
          {commentsCard}
          {rulesCard}
          {adminFooter}
        </>
      )}

      {matchTab === 'scorecard' && isCricket && scorecardView()}
      {matchTab === 'timeline' && timelineView}
      {matchTab === 'players' && playersView()}

      <MatchActionBar
        primary={primaryAction}
        commentCount={match.social.comment_count}
        onComments={() => setCommentsOpen(true)}
        onShare={() => shareMatch(match)}
      />

      {commentsSheet}
    </div>
  )
}

/**
 * Shown when the signed-in viewer has a pending invitation to this match: a
 * prominent Accept/Decline banner, plus (the first time this match page is
 * opened while the invite is pending — see `useInvitePrompt`) a popup
 * fronting the same choice immediately. Both open the shared response
 * dialog, wired to `POST /invitations/:id/respond`; accepting also offers to
 * confirm the match's score in the same step when one is already pending on
 * the viewer's side. On success it refreshes the match (so the roster/badge/
 * score update) and the notification badge (the matching invite notification
 * is now handled).
 */
function InviteBanner({
  match,
  currentUserId,
}: {
  match: Match
  currentUserId?: string
}) {
  const queryClient = useQueryClient()
  const invitation = myPendingInvitation(match, currentUserId)
  const matchKey = ['match', match.id]
  const [action, setAction] = useState<'accept' | 'decline' | null>(null)
  const [promptOpen, setPromptOpen] = useInvitePrompt(invitation?.id ?? null)

  const respond = useMutation({
    mutationFn: async (
      response: components['schemas']['InvitationResponse'],
    ) => {
      if (!invitation) return
      await respondToInvitation(invitation.id, response)
    },
    // Optimistically flip the viewer's invitation status in the match cache so
    // the banner (and the "You're invited" badge) disappear immediately, without
    // waiting for the round-trip or a refresh.
    onMutate: async (response) => {
      if (!currentUserId) return
      await queryClient.cancelQueries({ queryKey: matchKey })
      const previous = queryClient.getQueryData<Match>(matchKey)
      const status = response === 'accepted' ? 'accepted' : 'declined'
      if (previous) {
        queryClient.setQueryData<Match>(
          matchKey,
          withInvitationStatus(previous, currentUserId, status),
        )
      }
      return { previous }
    },
    // Roll back the optimistic patch if the request fails.
    onError: (_err, _response, context) => {
      if (context?.previous) {
        queryClient.setQueryData(matchKey, context.previous)
      }
    },
    // Reconcile with the server regardless of outcome, and refresh notifications
    // (the invite notification is now handled) and the feed (roster changed).
    onSettled: () => {
      queryClient.invalidateQueries({ queryKey: matchKey })
      queryClient.invalidateQueries({ queryKey: ['feed'] })
      queryClient.invalidateQueries({ queryKey: ['notifications'] })
      queryClient.invalidateQueries({
        queryKey: ['notifications-unread-count'],
      })
    },
  })

  if (!invitation) return null

  // Shared by both the banner's confirm dialog and the first-open popup —
  // covers the score-confirm sub-step, which the mutation above doesn't know
  // about (it only reconciles the invitation response itself).
  const handleResponded = () => {
    setAction(null)
    queryClient.invalidateQueries({ queryKey: matchKey })
    queryClient.invalidateQueries({ queryKey: ['profile-activity'] })
  }

  return (
    <>
      <div className="rounded-2xl border border-primary/30 bg-primary/5 p-4">
        <div className="flex items-start gap-3">
          <div className="flex size-9 shrink-0 items-center justify-center rounded-full bg-primary/10 text-primary">
            <MailOpen className="size-5" />
          </div>
          <div className="min-w-0 flex-1">
            <p className="text-sm font-medium">You've been invited to this match</p>
            <p className="text-xs text-muted-foreground">
              Accept to join the roster, or decline if you can't make it.
            </p>
            <div className="mt-3 flex gap-2">
              <Button size="sm" onClick={() => setAction('accept')}>
                Accept
              </Button>
              <Button
                size="sm"
                variant="outline"
                onClick={() => setAction('decline')}
              >
                Decline
              </Button>
            </div>
          </div>
        </div>
      </div>

      <InvitationResponseDialog
        open={action !== null}
        onOpenChange={(open) => !open && setAction(null)}
        action={action}
        name={match.name}
        matchId={match.id}
        respond={(response) => respond.mutateAsync(response)}
        onSuccess={handleResponded}
      />

      <InvitePromptDialog
        open={promptOpen}
        onOpenChange={setPromptOpen}
        name={match.name}
        matchId={match.id}
        respond={(response) => respond.mutateAsync(response)}
        onSuccess={handleResponded}
      />
    </>
  )
}

/**
 * "Cancel match" action: a two-step confirm (to avoid an accidental cancel),
 * then `PATCH { status: "cancelled" }`. On success refreshes the match (its
 * badge flips to Cancelled and the edit affordances disappear) and the feed.
 */
function CancelMatch({ match }: { match: Match }) {
  const queryClient = useQueryClient()
  const [confirming, setConfirming] = useState(false)

  const cancel = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.PATCH('/matches/{match_id}', {
        params: { path: { match_id: match.id } },
        body: { status: 'cancelled' },
      })
      if (error) throw new Error('Failed to cancel the match')
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['match', match.id] })
      queryClient.invalidateQueries({ queryKey: ['feed'] })
    },
  })

  if (!confirming) {
    return (
      <Button
        variant="ghost"
        className="text-sm text-destructive hover:text-destructive"
        onClick={() => setConfirming(true)}
      >
        Cancel match
      </Button>
    )
  }

  return (
    <div className="rounded-2xl border border-destructive/30 bg-destructive/5 p-4">
      <p className="text-sm font-medium">Cancel this match?</p>
      <p className="mt-0.5 text-xs text-muted-foreground">
        It'll be marked cancelled for everyone. You can't undo this here.
      </p>
      {cancel.isError && (
        <p className="mt-1 text-xs text-destructive">
          Something went wrong. Please try again.
        </p>
      )}
      <div className="mt-3 flex gap-2">
        <Button
          variant="destructive"
          size="sm"
          disabled={cancel.isPending}
          onClick={() => cancel.mutate()}
        >
          {cancel.isPending ? 'Cancelling…' : 'Yes, cancel it'}
        </Button>
        <Button
          variant="outline"
          size="sm"
          disabled={cancel.isPending}
          onClick={() => setConfirming(false)}
        >
          Keep match
        </Button>
      </div>
    </div>
  )
}

/**
 * "Delete match" action, shown instead of `CancelMatch` once nobody but the
 * caller is on the roster (mirrors the server's `DELETE /matches/:match_id`
 * guard). Same two-step confirm; on success the match is gone, so this
 * navigates away rather than refreshing the now-404ing detail query.
 */
function DeleteMatch({ match }: { match: Match }) {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const [confirming, setConfirming] = useState(false)

  const remove = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.DELETE('/matches/{match_id}', {
        params: { path: { match_id: match.id } },
      })
      if (error) throw new Error('Failed to delete the match')
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['feed'] })
      queryClient.invalidateQueries({ queryKey: ['profile-activity'] })
      navigate('/')
    },
  })

  if (!confirming) {
    return (
      <Button
        variant="ghost"
        className="text-sm text-destructive hover:text-destructive"
        onClick={() => setConfirming(true)}
      >
        Delete match
      </Button>
    )
  }

  return (
    <div className="rounded-2xl border border-destructive/30 bg-destructive/5 p-4">
      <p className="text-sm font-medium">Delete this match?</p>
      <p className="mt-0.5 text-xs text-muted-foreground">
        It'll be gone for good — there's no undo.
      </p>
      {remove.isError && (
        <p className="mt-1 text-xs text-destructive">
          Something went wrong. Please try again.
        </p>
      )}
      <div className="mt-3 flex gap-2">
        <Button
          variant="destructive"
          size="sm"
          disabled={remove.isPending}
          onClick={() => remove.mutate()}
        >
          {remove.isPending ? 'Deleting…' : 'Yes, delete it'}
        </Button>
        <Button
          variant="outline"
          size="sm"
          disabled={remove.isPending}
          onClick={() => setConfirming(false)}
        >
          Keep match
        </Button>
      </div>
    </div>
  )
}

/**
 * "Leave match" action: same two-step confirm as `CancelMatch`, then `POST
 * /matches/:id/leave`. The owner can't leave this way — the server rejects
 * it — so rather than duplicate `LeaveTeamDialog`'s in-dialog "pick a new
 * owner" picker, this just points them at the roster's own "Make owner"
 * button (`SideRoster`'s `ShieldPlus` affordance, next to each other
 * accepted player) and asks them to come back once they've handed it off.
 */
function LeaveMatch({ match, isOwner }: { match: Match; isOwner: boolean }) {
  const queryClient = useQueryClient()
  const [confirming, setConfirming] = useState(false)

  const leave = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.POST('/matches/{match_id}/leave', {
        params: { path: { match_id: match.id } },
      })
      if (error) throw new Error('Failed to leave the match')
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['match', match.id] })
      queryClient.invalidateQueries({ queryKey: ['feed'] })
      queryClient.invalidateQueries({ queryKey: ['profile-activity'] })
    },
  })

  if (!confirming) {
    return (
      <Button
        variant="ghost"
        className="text-sm text-destructive hover:text-destructive"
        onClick={() => setConfirming(true)}
      >
        Leave match
      </Button>
    )
  }

  if (isOwner) {
    return (
      <div className="rounded-2xl border p-4">
        <p className="text-sm font-medium">Transfer ownership first</p>
        <p className="mt-0.5 text-xs text-muted-foreground">
          As owner, hand the role to someone else — tap "Make owner" next to
          their name in the roster above — before you can leave.
        </p>
        <div className="mt-3">
          <Button variant="outline" size="sm" onClick={() => setConfirming(false)}>
            Got it
          </Button>
        </div>
      </div>
    )
  }

  return (
    <div className="rounded-2xl border border-destructive/30 bg-destructive/5 p-4">
      <p className="text-sm font-medium">Leave this match?</p>
      <p className="mt-0.5 text-xs text-muted-foreground">
        You'll need to be invited or added again to rejoin.
      </p>
      {leave.isError && (
        <p className="mt-1 text-xs text-destructive">
          Something went wrong. Please try again.
        </p>
      )}
      <div className="mt-3 flex gap-2">
        <Button
          variant="destructive"
          size="sm"
          disabled={leave.isPending}
          onClick={() => leave.mutate()}
        >
          {leave.isPending ? 'Leaving…' : 'Yes, leave'}
        </Button>
        <Button
          variant="outline"
          size="sm"
          disabled={leave.isPending}
          onClick={() => setConfirming(false)}
        >
          Stay in match
        </Button>
      </div>
    </div>
  )
}
