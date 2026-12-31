import { Check, Clock, MapPin } from 'lucide-react'
import { showsPlayerPictures, SidePlayers } from '@/components/agon/SidePlayers'
import type { components } from '@/types/api'
import { cn } from '@/lib/utils'
import { RankedBadge } from './RankedBadge'
import { directionsUrl } from '@/lib/location'
import { PlaceChip } from './MatchLocation'
import { Avatar } from './Avatar'
import {
  initials,
  matchHasUnassignedPlayers,
  matchSpotsLeftLabel,
  sideDisplayName,
  sidePlayerCountLabel,
  sideTeamHint,
} from '@/lib/members'
import type { ScorePlayers } from '@/lib/members'
import { sportLabel, SPORT_ICON_TINT, type MatchType } from '@/lib/sports'
import { countdownLabel, isStartingSoon, shortDate, timeOfDay } from '@/lib/datetime'
import { cricketFormat, cricketFormatLabel, type CricketFormat } from '@/lib/matchFormat'
import {
  currentMinute,
  eventClockLabel,
  liveClockLabel,
  phaseFromState,
  phaseLabel,
  playerNameFor as footballPlayerNameFor,
  recentEvents,
  type FootballPeriodTimes,
  type FootballScore,
} from '@/lib/liveScore'
import {
  chaseInfoFromState,
  currentInnings,
  currentOverDeliveries,
  deliveryChipLabel,
  formatOvers,
  isChipHighlighted,
  topCricketPerformers,
  type CricketScore,
} from '@/lib/cricketScore'
import {
  currentMinute as netballCurrentMinute,
  describeEvent as describeNetballEvent,
  eventClockLabel as netballEventClockLabel,
  liveClockLabel as netballLiveClockLabel,
  phaseFromState as netballPhaseFromState,
  phaseLabel as netballPhaseLabel,
  recentEvents as recentNetballEvents,
  type NetballScore,
} from '@/lib/netballScore'
import { netballFormat } from '@/lib/matchFormat'
import { teamCrestColor } from '@/lib/sideColours'
import { FootballScorersBySide } from './FootballScorersBySide'
import { NetballScorersBySide } from './NetballScorersBySide'
import { sizedImageUrl } from '@/lib/images'

type Match = components['schemas']['Match']
type FeedMatch = components['schemas']['FeedMatch']
type SearchMatch = components['schemas']['SearchMatch']
type MatchSide = components['schemas']['MatchSide']
type Location = components['schemas']['Location']
type MatchLike = Match | FeedMatch | SearchMatch
type FootballGoalEvent = components['schemas']['FootballGoalEvent']
type NetballGoalEvent = components['schemas']['NetballGoalEvent']

// ---------------------------------------------------------------------------
// Shared header — the 40×40 icon/avatar badge, title + subtitle, and the
// live pill on the right, per the "Agon redesign" canvas
// (`Tiles.dc.html`/`Main.dc.html`). Football and cricket each supply their
// own badge (team-initials avatar vs. a sport-icon tile) and subtitle text.
// ---------------------------------------------------------------------------

function LivePill({ children }: { children: React.ReactNode }) {
  return (
    <span className="flex h-6 shrink-0 items-center gap-1.5 rounded-full bg-destructive px-2.5 text-[11px] font-bold tracking-wide text-destructive-foreground">
      <span className="size-1.5 rounded-full bg-destructive-foreground" />
      {children}
    </span>
  )
}

// ---------------------------------------------------------------------------
// Scheduled tiles — the "Agon redesign" canvas's "More feed tiles" board
// (`Tiles.dc.html`): a quiet blue "SCHEDULED" pill normally, switching to an
// amber "KICKS OFF IN …" countdown pill (same pulsing-dot treatment as
// `LivePill`, but amber — amber never means "live") inside the hour, plus a
// matching info row (plain location, or "Kicks off at HH:mm · location" once
// it's counting down).
// ---------------------------------------------------------------------------

/** The header's right-side pill for a scheduled match — swaps to the
 *  starting-soon countdown once `isStartingSoon(startsAt)`. */
function ScheduledPill({ startsAt }: { startsAt: string }) {
  if (isStartingSoon(startsAt)) {
    return (
      <span className="flex h-6 shrink-0 items-center gap-1.5 rounded-full bg-warning px-2.5 text-[11px] font-bold tracking-wide text-warning-foreground">
        <span className="size-1.5 rounded-full bg-warning-foreground" />
        KICKS OFF IN {countdownLabel(startsAt)}
      </span>
    )
  }
  return (
    <span className="flex h-6 shrink-0 items-center rounded-full bg-accent px-2.5 text-[11px] font-bold tracking-wide text-accent-foreground">
      SCHEDULED
    </span>
  )
}

/** The location row under a scheduled match's side rows — a plain location
 *  line normally, or (starting soon) an amber-tinted "Kicks off at HH:mm ·
 *  location" line that restates the countdown's headline fact. Renders
 *  nothing when there's neither a location nor a soon-enough kickoff to call
 *  out. */
function ScheduledInfoRow({
  startsAt,
  location,
}: {
  startsAt: string
  location?: Location | null
}) {
  const locationText = location?.text
  if (isStartingSoon(startsAt)) {
    return (
      <div className="mt-2.5 flex items-center gap-2 rounded-xl bg-warning/15 px-3 py-2.5 text-sm text-warning-foreground">
        <Clock className="size-4 shrink-0" />
        <span className="truncate">
          Kicks off at {timeOfDay(startsAt)}
          {locationText && ` · ${locationText}`}
        </span>
      </div>
    )
  }
  if (!locationText) return null
  const linked = directionsUrl(location) !== undefined
  return (
    <div className="mt-2.5 flex items-center gap-2 rounded-xl bg-muted/50 px-3 py-2.5 text-sm text-muted-foreground">
      {linked ? <PlaceChip /> : <MapPin className="size-4 shrink-0" />}
      <span className={cn('truncate', linked && 'font-semibold text-foreground')}>{locationText}</span>
    </div>
  )
}

/** A scheduled tile's per-side roster count, or nothing once the match has
 *  unassigned players — the unassigned don't show up in either side's
 *  count, so showing both side counts would understate how full the game
 *  actually is. `ScheduledSpotsLeftRow` shows the match's total capacity
 *  instead in that case. */
function ScheduledSideCount({
  side,
  spotsLeftLabel,
}: {
  side: MatchSide | undefined
  spotsLeftLabel?: string
}) {
  if (spotsLeftLabel) return null
  return <span className="shrink-0 text-xs text-muted-foreground">{sidePlayerCountLabel(side)}</span>
}

/** The match-wide "N spots left" line that replaces the per-side roster
 *  counts once the match has unassigned players. */
function ScheduledSpotsLeftRow({ label }: { label?: string }) {
  if (!label) return null
  return <p className="text-right text-xs text-muted-foreground">{label}</p>
}

function CardHeader({
  badge,
  title,
  subtitle,
  locationText,
  live,
  ranked,
  onOpen,
}: {
  badge: React.ReactNode
  title: string
  subtitle: string
  locationText?: string
  live?: React.ReactNode
  /** Whether to mark the match ranked. Here rather than in each sport's
   *  body because every redesigned sport shares this header, and a chip
   *  added per sport is a chip missing from the next sport added. */
  ranked?: boolean
  onOpen?: () => void
}) {
  return (
    <button type="button" onClick={onOpen} className="flex w-full items-center gap-3 p-3.5 text-left">
      {badge}
      <div className="min-w-0 flex-1">
        <p className="truncate text-base font-bold leading-tight">{title}</p>
        <p className="truncate text-[13px] text-muted-foreground">{subtitle}</p>
        {locationText && (
          <p className="flex items-center gap-1 text-[13px] text-muted-foreground">
            <MapPin className="size-3 shrink-0" />
            <span className="truncate">{locationText}</span>
          </p>
        )}
      </div>
      {(live || ranked) && (
        /* Stacked, because a match can be both: the live/scheduled pill is
           about right now and goes on top, the ranked chip is a standing
           fact about the match and sits under it. */
        <div className="flex shrink-0 flex-col items-end gap-1.5">
          {live}
          {ranked && <RankedBadge />}
        </div>
      )}
    </button>
  )
}

/** Sport-icon badge (pastel tint + stroke icon) — used for the header badge
 *  of every redesigned sport. Per James's team-crests spec, the header badge
 *  is ALWAYS the plain sport icon; a team's own crest never goes there (it
 *  shows next to the side's name in the score row instead — see
 *  `TeamCrestBadge`/`SideMarkerOrCrest` below). */
function SportIconBadge({ sport }: { sport: MatchType }) {
  const tint = SPORT_ICON_TINT[sport] ?? { bg: '#EAEFFC', stroke: '#1E3FA8' }
  return (
    <span
      className="flex size-10 shrink-0 items-center justify-center rounded-2xl"
      style={{ background: tint.bg }}
    >
      <SportGlyph sport={sport} stroke={tint.stroke} />
    </span>
  )
}

/** The bat/ball icon from the redesign canvas's cricket tiles — no lucide
 *  equivalent, so reused verbatim from `Tiles.dc.html`'s inline SVG. */
function CricketBatIcon({ stroke }: { stroke: string }) {
  return (
    <svg
      width="22"
      height="22"
      viewBox="0 0 24 24"
      fill="none"
      stroke={stroke}
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M17 3l4 4-10 10-4-4z" />
      <path d="M7 13l-3.5 3.5a1.5 1.5 0 0 0 2 2L9 15" />
      <circle cx="18.5" cy="17.5" r="2" />
    </svg>
  )
}

/** The tennis-ball icon from the redesign canvas's tennis tiles — reused
 *  verbatim from `Tiles.dc.html`, same as `CricketBatIcon`. Also stands in
 *  for badminton, which the canvas has no mock for (see
 *  `TennisFeedCardBody`'s doc comment on that judgment call). */
function TennisBallIcon({ stroke }: { stroke: string }) {
  return (
    <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke={stroke} strokeWidth="2" strokeLinecap="round">
      <circle cx="12" cy="12" r="9" />
      <path d="M5.5 5.8a9 9 0 0 1 0 12.4M18.5 5.8a9 9 0 0 0 0 12.4" />
    </svg>
  )
}

/** The squash-racket icon from the redesign canvas's squash tile — reused
 *  verbatim from `Tiles.dc.html`. */
function SquashRacketIcon({ stroke }: { stroke: string }) {
  return (
    <svg
      width="22"
      height="22"
      viewBox="0 0 24 24"
      fill="none"
      stroke={stroke}
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <ellipse cx="14" cy="9" rx="5.5" ry="6.5" transform="rotate(35 14 9)" />
      <path d="M10.2 14.2L4 20.5" />
      <circle cx="19" cy="19" r="1.6" />
    </svg>
  )
}

/** No mock covers badminton or table_tennis (see `RedesignedSportCard.tsx`'s
 *  top-level doc comment / the PR description for that judgment call) — this
 *  is a plain hand-drawn shuttlecock, in the same stroke style as the other
 *  sport badges, standing in until a real mock exists. */
function ShuttlecockIcon({ stroke }: { stroke: string }) {
  return (
    <svg
      width="22"
      height="22"
      viewBox="0 0 24 24"
      fill="none"
      stroke={stroke}
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <circle cx="12" cy="17.5" r="1.8" />
      <path d="M12 15.7L8 6M12 15.7V5M12 15.7l4-9.7" />
      <path d="M8 6h8" />
    </svg>
  )
}

/** Table tennis's paddle-and-ball icon — a rounded rectangular bat (vs.
 *  squash's strung oval) to tell the two apart at a glance; same judgment
 *  call as `ShuttlecockIcon` above. */
function TableTennisIcon({ stroke }: { stroke: string }) {
  return (
    <svg
      width="22"
      height="22"
      viewBox="0 0 24 24"
      fill="none"
      stroke={stroke}
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <rect x="3.5" y="3" width="9" height="11" rx="2.5" transform="rotate(-25 8 8.5)" />
      <path d="M11.5 13l5.5 5.5" />
      <circle cx="18.5" cy="18.5" r="1.8" />
    </svg>
  )
}

/** A solid padel bat with its holes, in the same stroke style as the other
 *  sport badges. */
function PadelRacketIcon({ stroke }: { stroke: string }) {
  return (
    <svg
      width="22"
      height="22"
      viewBox="0 0 24 24"
      fill="none"
      stroke={stroke}
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M14 3c4 0 7 3 7 7s-3.500 7-7.500 7c-1.500 0-2.500-.5-3.500-1l-2-2c-.5-1-1-2-1-3.500C7 6.500 10 3 14 3z" />
      <path d="M9 15l-5.500 5.500" />
      <path d="M13 8h.01M17 8h.01M15 11h.01M13 13.500h.01" />
    </svg>
  )
}

/** The soccer-ball icon from the redesign canvas's football tiles — reused
 *  verbatim from `Tiles.dc.html`, same as `CricketBatIcon`. */
function FootballIcon({ stroke }: { stroke: string }) {
  return (
    <svg
      width="22"
      height="22"
      viewBox="0 0 24 24"
      fill="none"
      stroke={stroke}
      strokeWidth="2.2"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <circle cx="12" cy="12" r="9" />
      <path d="M12 7.2l3.8 2.8-1.5 4.6h-4.6l-1.5-4.6z" />
      <path d="M12 3v4.2M4 8.6l3 1.7M20 8.6l-3 1.7M7.4 19.2l1.3-4.7M16.6 19.2l-1.3-4.7" />
    </svg>
  )
}

/** No mock covers netball (same situation as `ShuttlecockIcon`/
 *  `TableTennisIcon` above) — a plain hand-drawn hoop-and-ball, in the same
 *  stroke style as the other sport badges, standing in until a real mock
 *  exists. */
function NetballIcon({ stroke }: { stroke: string }) {
  return (
    <svg
      width="22"
      height="22"
      viewBox="0 0 24 24"
      fill="none"
      stroke={stroke}
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M12 3v3.5" />
      <rect x="8" y="3" width="8" height="3" rx="1" />
      <circle cx="12" cy="14" r="7" />
      <path d="M12 7v14M5 14h14" />
    </svg>
  )
}

/** Which sport-specific icon `SportIconBadge` draws. */
function SportGlyph({ sport, stroke }: { sport: MatchType; stroke: string }) {
  switch (sport) {
    case 'football':
      return <FootballIcon stroke={stroke} />
    case 'netball':
      return <NetballIcon stroke={stroke} />
    case 'cricket':
      return <CricketBatIcon stroke={stroke} />
    case 'tennis':
    case 'badminton':
      return sport === 'tennis' ? <TennisBallIcon stroke={stroke} /> : <ShuttlecockIcon stroke={stroke} />
    case 'squash':
      return <SquashRacketIcon stroke={stroke} />
    case 'padel':
      return <PadelRacketIcon stroke={stroke} />
    case 'table_tennis':
      return <TableTennisIcon stroke={stroke} />
    default:
      return <CricketBatIcon stroke={stroke} />
  }
}

/** A side's colored score-row marker — filled primary square for the
 *  leading/winning side, a bordered white square for the other. Shared shape
 *  between football's square markers and could extend to other sports later. */
/** `colour`, when the side has one (an ad-hoc side, or a derby side sharing
 *  its team with the other side — see `MatchSide.colour`'s doc comment),
 *  renders as the dot's actual fill; otherwise falls back to the old
 *  leading/trailing treatment (a plain team-less side predates this field,
 *  or one linked to a team with no colour of its own). */
function SideMarker({ leading, colour }: { leading: boolean; colour?: string }) {
  if (colour) {
    return <span className="size-3.5 shrink-0 rounded-[5px]" style={{ backgroundColor: colour }} />
  }
  return (
    <span
      className={cn(
        'size-3.5 shrink-0 rounded-[5px]',
        leading ? 'bg-primary' : 'border-2 border-muted-foreground/30 bg-card',
      )}
    />
  )
}

/** The pictures beside a racket side's name: both players of a small side,
 *  or a lone player's. */
function RosterAvatar({ side, name }: { side: MatchSide | undefined; name: string }) {
  if (showsPlayerPictures(side)) return <SidePlayers side={side} size={24} />
  if (side?.roster_preview?.length !== 1) return null
  return <Avatar name={name} imageUrl={side.roster_preview[0].avatar_url} size="sm" />
}

function WinnerCheck() {
  return <Check className="size-4 shrink-0 text-primary" aria-label="Winner" />
}

// ---------------------------------------------------------------------------
// Team crests — a side linked to a real team shows its crest next to its
// name instead of the plain colored dot (`SideMarker`), per James's
// "team crests" design-canvas follow-up (`Tiles.dc.html`'s "Team sides —"
// mock sections). The header badge stays the plain sport icon in every case
// (see `SportIconBadge`'s doc comment) — crests only ever appear here, in the
// score row.
// ---------------------------------------------------------------------------

/** 22×22 team crest — the team's own logo image if it has one, else its
 *  initials on a solid, deterministically-colored circle (`teamCrestColor`).
 *  `cornerTag`, when given, adds the small 9px kit-colour tag used for the
 *  "a team playing itself" case — filled with `colour` when this derby side
 *  has its own (see `MatchSide.colour`), else falling back to the same
 *  primary-filled vs. white-bordered coloring `SideMarker` uses for the plain
 *  dot (`leading`). */
function TeamCrestBadge({
  side,
  cornerTag,
}: {
  side: MatchSide | undefined
  cornerTag?: { leading: boolean; colour?: string }
}) {
  const teamId = side?.team_id ?? ''
  const label = initials(side?.team_name ?? sideDisplayName(side))
  const crest = side?.team_logo?.image_url ? (
    <span className="block size-[22px] shrink-0 overflow-hidden rounded-full">
      <img src={sizedImageUrl(side.team_logo.image_url, 22)} alt="" className="size-full object-cover" loading="lazy" />
    </span>
  ) : (
    <span
      className="flex size-[22px] shrink-0 items-center justify-center rounded-full text-[8px] font-bold text-white"
      style={{ background: teamCrestColor(teamId) }}
    >
      {label}
    </span>
  )

  if (!cornerTag) return crest

  return (
    <span className="relative inline-block size-[22px] shrink-0">
      {crest}
      <span
        className={cn(
          'absolute -bottom-[3px] -right-[3px] size-[9px] rounded-[3px] border-2 border-card',
          !cornerTag.colour && (cornerTag.leading ? 'bg-primary' : 'border-muted-foreground/30 bg-card'),
        )}
        style={cornerTag.colour ? { backgroundColor: cornerTag.colour } : undefined}
      />
    </span>
  )
}

/** Drop-in replacement for a bare `<SideMarker leading={...} />` in a score
 *  row: renders the team crest when the side is linked to a team
 *  (`side.team_id` set), else falls back to the existing plain dot. Pass
 *  `selfPlay` when both sides of the match share the same team id, so the
 *  crest also gets the small kit-colour corner tag. */
function SideMarkerOrCrest({
  side,
  leading,
  selfPlay,
}: {
  side: MatchSide | undefined
  leading: boolean
  selfPlay?: boolean
}) {
  if (side?.team_id) {
    return (
      <TeamCrestBadge
        side={side}
        cornerTag={selfPlay ? { leading, colour: side.colour } : undefined}
      />
    )
  }
  if (showsPlayerPictures(side)) return <SidePlayers side={side} size={24} />
  return <SideMarker leading={leading} colour={side?.colour} />
}

/** The muted "playing itself" note shown between the header and the score
 *  rows when both sides are linked to the same team (an internal/training
 *  match) — e.g. "**Riverside FC** playing itself · Firsts vs Seconds", per
 *  the design canvas's mock. */
function SelfPlayNote({ teamName, nameA, nameB }: { teamName: string; nameA: string; nameB: string }) {
  return (
    <div className="mx-3.5 mb-3 flex items-center gap-2 rounded-xl bg-muted/50 p-3 text-sm text-foreground/80">
      <span>
        <b className="font-semibold text-foreground">{teamName}</b> playing itself · {nameA} vs {nameB}
      </span>
    </div>
  )
}

/** The bold-name + small muted caption line shown under a side's name when
 *  `sideTeamHint(side)` has something to say (a custom side name, or the
 *  self-play case's "Firsts"/"Riverside FC" pair) — the design canvas's
 *  two-line name pattern. */
function SideNameWithHint({ name, hint }: { name: string; hint: string | undefined }) {
  return (
    <span className="truncate">
      {name}
      {hint && <span className="block truncate text-[11px] font-medium text-muted-foreground">{hint}</span>}
    </span>
  )
}

// ---------------------------------------------------------------------------
// Football
// ---------------------------------------------------------------------------

export function FootballFeedCardBody({
  match,
  sideA,
  sideB,
  nameA,
  nameB,
  isLive,
  liveState,
  finishedHeadline,
  finishedGoals,
  finishedPlayers,
  finishedPeriodTimes,
  aWon,
  bWon,
  startsAt,
  onOpen,
}: {
  match: MatchLike
  sideA: MatchSide | undefined
  sideB: MatchSide | undefined
  nameA: string
  nameB: string
  isLive: boolean
  liveState: FootballScore | null
  /** The confirmed/pending goal tally by side id, for a finished match — the
   *  same map `displayScore`/`headlineBySide` already produce for the
   *  generic score box, since a finished football match's score comes from
   *  `match.confirmed_score`/`pending_score`, not the live poll. */
  finishedHeadline?: Record<string, number>
  finishedGoals: FootballGoalEvent[] | null
  finishedPlayers?: ScorePlayers
  finishedPeriodTimes?: FootballPeriodTimes
  aWon?: boolean
  bWon?: boolean
  startsAt: string
  onOpen?: () => void
}) {
  // A scheduled match has no score yet — it falls into neither `isLive` nor
  // "finished" (`!isLive` used to mean "finished" alone, so a scheduled game
  // rendered as a fabricated "0–0, Full time"; see the roster-count/"vs"
  // treatment below, matching `FootballMatchView`'s existing scheduled state).
  const isScheduled = match.status === 'scheduled'
  const spotsLeftLabel = isScheduled && matchHasUnassignedPlayers(match) ? matchSpotsLeftLabel(match) : undefined
  const goalsForLive = (sideId: string | undefined) =>
    liveState && sideId ? (liveState.score[sideId] ?? 0) : 0
  const goalsA = isLive ? goalsForLive(sideA?.id) : (finishedHeadline?.[sideA?.id ?? ''] ?? 0)
  const goalsB = isLive ? goalsForLive(sideB?.id) : (finishedHeadline?.[sideB?.id ?? ''] ?? 0)
  const aLeading = isLive ? goalsA > goalsB : !!aWon
  const bLeading = isLive ? goalsB > goalsA : !!bWon
  const selfPlay = !!sideA?.team_id && sideA.team_id === sideB?.team_id
  const selfPlayTeamName = selfPlay ? (sideA?.team_name ?? sideDisplayName(sideA) ?? '') : null

  const subtitle = isLive
    ? liveState
      ? `${sportLabel('football')} · ${phaseLabel(phaseFromState(liveState))}`
      : sportLabel('football')
    : `${sportLabel('football')} · ${shortDate(startsAt)}`

  const minute = liveState ? currentMinute(liveState) : null
  const progressPct = minute !== null ? Math.max(0, Math.min(100, (minute / 90) * 100)) : null

  const latestGoals = liveState
    ? recentEvents(liveState, 6)
        .filter((e) => e.kind === 'goal' || e.kind === 'own_goal' || e.kind === 'penalty')
        .slice(0, 2)
    : []

  return (
    <>
      <CardHeader
        badge={<SportIconBadge sport="football" />}
        title={match.name}
        subtitle={subtitle}
        locationText={isScheduled ? undefined : match.location?.text}
        live={
          isLive ? (
            <LivePill>{liveState ? liveClockLabel(liveState) : 'LIVE'}</LivePill>
          ) : isScheduled ? (
            <ScheduledPill startsAt={startsAt} />
          ) : undefined
        }
        ranked={match.ranked}
        onOpen={onOpen}
      />

      {selfPlay && selfPlayTeamName && (
        <SelfPlayNote teamName={selfPlayTeamName} nameA={nameA} nameB={nameB} />
      )}

      <button type="button" onClick={onOpen} className="block w-full px-3.5 pb-4 text-left">
        {!isLive && !isScheduled && (
          <p className="mb-1 text-right text-xs font-semibold text-muted-foreground">Full time</p>
        )}
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center gap-3">
            <SideMarkerOrCrest side={sideA} leading={aLeading} selfPlay={selfPlay} />
            <span
              className={cn(
                'flex min-w-0 flex-1 items-center gap-1.5 truncate text-lg',
                isScheduled || aLeading ? 'font-bold' : 'font-medium text-muted-foreground',
              )}
            >
              <SideNameWithHint name={nameA} hint={sideTeamHint(sideA)} />
              {!isLive && !isScheduled && aWon && <WinnerCheck />}
            </span>
            {isScheduled ? (
              <ScheduledSideCount side={sideA} spotsLeftLabel={spotsLeftLabel} />
            ) : (
              <span
                className={cn(
                  'font-display leading-none',
                  aLeading ? 'text-4xl font-extrabold' : 'text-4xl font-extrabold text-muted-foreground',
                )}
              >
                {goalsA}
              </span>
            )}
          </div>
          <div className="flex items-center gap-3">
            <SideMarkerOrCrest side={sideB} leading={bLeading} selfPlay={selfPlay} />
            <span
              className={cn(
                'flex min-w-0 flex-1 items-center gap-1.5 truncate text-lg',
                isScheduled || bLeading ? 'font-bold' : 'font-medium text-muted-foreground',
              )}
            >
              <SideNameWithHint name={nameB} hint={sideTeamHint(sideB)} />
              {!isLive && !isScheduled && bWon && <WinnerCheck />}
            </span>
            {isScheduled ? (
              <ScheduledSideCount side={sideB} spotsLeftLabel={spotsLeftLabel} />
            ) : (
              <span
                className={cn(
                  'font-display leading-none',
                  bLeading ? 'text-4xl font-extrabold' : 'text-4xl font-extrabold text-muted-foreground',
                )}
              >
                {goalsB}
              </span>
            )}
          </div>
        </div>

        {isScheduled && <ScheduledSpotsLeftRow label={spotsLeftLabel} />}
        {isScheduled && <ScheduledInfoRow startsAt={startsAt} location={match.location} />}

        {isLive && progressPct !== null && (
          <div className="mt-3 h-1 overflow-hidden rounded-full bg-muted">
            <div className="h-1 rounded-full bg-destructive" style={{ width: `${progressPct}%` }} />
          </div>
        )}

        {isLive && liveState && latestGoals.length > 0 && (
          <div className="mt-3 flex flex-col gap-2 rounded-xl bg-muted/50 p-3">
            <span className="text-xs font-bold tracking-wide text-muted-foreground">LATEST</span>
            {latestGoals.map((event, i) => {
              const scorer = footballPlayerNameFor(match, event.player_id, liveState.players)
              const assist = footballPlayerNameFor(match, event.assist_player_id, liveState.players)
              const isSideA = event.side_id === sideA?.id
              return (
                <div key={i} className="flex items-center gap-2.5 text-sm">
                  <span className="w-8 shrink-0 font-bold text-muted-foreground">
                    {eventClockLabel(event, liveState.period_times)}
                  </span>
                  <span
                    className={cn(
                      'size-2 shrink-0 rounded-[3px]',
                      isSideA ? 'bg-primary' : 'border border-muted-foreground/40 bg-card',
                    )}
                  />
                  <span className="truncate">
                    <b className="font-semibold">{scorer ?? 'Unknown'}</b> scores
                    {assist && <> · assist {assist}</>}
                  </span>
                </div>
              )
            })}
          </div>
        )}

        {!isLive && !isScheduled && finishedGoals && (
          <FootballScorersBySide
            goals={finishedGoals}
            match={match}
            players={finishedPlayers}
            periodTimes={finishedPeriodTimes}
            sideA={sideA}
            sideB={sideB}
            className="mt-3 border-t-0 pt-0 text-[13px]"
          />
        )}
      </button>
    </>
  )
}

// ---------------------------------------------------------------------------
// Cricket
// ---------------------------------------------------------------------------

function BallStrip({ score, format }: { score: CricketScore; format: CricketFormat }) {
  const innings = currentInnings(score)
  if (!innings) return null
  const overBalls = currentOverDeliveries(score.recent_deliveries ?? [])
  const placeholders = Math.max(0, format.balls_per_over - overBalls.length)

  return (
    <div className="mt-3 flex items-center gap-2.5 rounded-xl bg-muted/50 p-3">
      <span className="shrink-0 text-[13px] font-semibold text-muted-foreground">This over</span>
      <div className="flex flex-1 justify-end gap-1.5">
        {overBalls.map((d, i) => {
          const kind = isChipHighlighted(d)
          return (
            <span
              key={i}
              className={cn(
                'flex size-[30px] shrink-0 items-center justify-center rounded-full text-[13px] font-bold',
                kind === 'boundary' && 'bg-primary text-primary-foreground',
                kind === 'wicket' && 'bg-destructive text-destructive-foreground',
                kind === null && (deliveryChipLabel(d) === '·' ? 'bg-card text-muted-foreground' : 'bg-card'),
              )}
            >
              {deliveryChipLabel(d)}
            </span>
          )
        })}
        {Array.from({ length: placeholders }).map((_, i) => (
          <span
            key={`ph-${i}`}
            className="size-[30px] shrink-0 rounded-full border-[1.5px] border-dashed border-muted-foreground/30"
          />
        ))}
      </div>
    </div>
  )
}

export function CricketFeedCardBody({
  match,
  sideA,
  sideB,
  nameA,
  nameB,
  isLive,
  liveState,
  finishedScore,
  aWon,
  bWon,
  description,
  startsAt,
  onOpen,
}: {
  match: MatchLike
  sideA: MatchSide | undefined
  sideB: MatchSide | undefined
  nameA: string
  nameB: string
  isLive: boolean
  liveState: CricketScore | null
  finishedScore: CricketScore | null
  aWon?: boolean
  bWon?: boolean
  description: string | null
  startsAt: string
  onOpen?: () => void
}) {
  const isScheduled = match.status === 'scheduled'
  const spotsLeftLabel = isScheduled && matchHasUnassignedPlayers(match) ? matchSpotsLeftLabel(match) : undefined
  const format = cricketFormat(match.format)
  const activeScore = liveState ?? finishedScore
  const innings = (sideId: string | undefined) =>
    activeScore?.innings.find((i) => i.batting_side_id === sideId)

  const battingSideId = liveState ? currentInnings(liveState)?.batting_side_id : undefined
  const aBatting = isLive && battingSideId === sideA?.id
  const bBatting = isLive && battingSideId === sideB?.id
  const aHeadline = isLive ? aBatting : !!aWon
  const bHeadline = isLive ? bBatting : !!bWon
  const selfPlay = !!sideA?.team_id && sideA.team_id === sideB?.team_id
  const selfPlayTeamName = selfPlay ? (sideA?.team_name ?? sideDisplayName(sideA) ?? '') : null

  const subtitle = isLive
    ? `${sportLabel('cricket')} · ${cricketFormatLabel(format)} · ${
        activeScore ? `${ordinal(activeScore.innings.length)} innings` : 'Live'
      }`
    : `${sportLabel('cricket')} · ${cricketFormatLabel(format)} · ${shortDate(startsAt)}`

  const chase =
    isLive && liveState
      ? chaseInfoFromState(match, { innings: liveState.innings, awaiting_next_innings: liveState.awaiting_next_innings ?? true }, format)
      : null

  const { topBat, topBowler } = finishedScore
    ? topCricketPerformers(finishedScore, match)
    : { topBat: null, topBowler: null }

  const row = (
    side: MatchSide | undefined,
    name: string,
    headline: boolean,
    batting: boolean,
    winner: boolean,
  ) => {
    const inn = innings(side?.id)
    return (
      <div className="flex items-baseline gap-2.5">
        {side?.team_id && <SideMarkerOrCrest side={side} leading={headline} selfPlay={selfPlay} />}
        <span
          className={cn(
            'flex min-w-0 flex-1 items-center gap-2 truncate text-[17px]',
            isScheduled || headline ? 'font-bold' : 'font-medium text-muted-foreground',
          )}
        >
          <SideNameWithHint name={name} hint={sideTeamHint(side)} />
          {!isLive && !isScheduled && winner && <WinnerCheck />}
          {batting && <span className="size-2 shrink-0 rounded-[3px] bg-destructive" aria-label="Batting" />}
        </span>
        {isScheduled ? (
          <ScheduledSideCount side={side} spotsLeftLabel={spotsLeftLabel} />
        ) : (
          <>
            {inn && (
              <span className="shrink-0 text-[13px] text-muted-foreground">{formatOvers(inn.overs)} ov</span>
            )}
            <span
              className={cn(
                'font-display leading-none',
                headline ? 'text-4xl font-extrabold' : 'text-2xl font-bold text-muted-foreground',
              )}
            >
              {inn ? `${inn.runs}/${inn.wickets}` : 'Yet to bat'}
            </span>
          </>
        )}
      </div>
    )
  }

  return (
    <>
      <CardHeader
        badge={<SportIconBadge sport="cricket" />}
        title={match.name}
        subtitle={subtitle}
        locationText={isScheduled ? undefined : match.location?.text}
        live={
          isLive ? (
            <LivePill>LIVE</LivePill>
          ) : isScheduled ? (
            <ScheduledPill startsAt={startsAt} />
          ) : undefined
        }
        ranked={match.ranked}
        onOpen={onOpen}
      />

      {selfPlay && selfPlayTeamName && (
        <SelfPlayNote teamName={selfPlayTeamName} nameA={nameA} nameB={nameB} />
      )}

      <button type="button" onClick={onOpen} className="block w-full px-3.5 pb-4 text-left">
        <div className="flex flex-col gap-1.5">
          {row(sideA, nameA, aHeadline, aBatting, !!aWon)}
          {row(sideB, nameB, bHeadline, bBatting, !!bWon)}
        </div>

        {isScheduled && <ScheduledSpotsLeftRow label={spotsLeftLabel} />}
        {isScheduled && <ScheduledInfoRow startsAt={startsAt} location={match.location} />}

        {isLive && chase && (
          <p className="mt-2.5 text-sm text-foreground/80">
            Need <b className="font-bold text-foreground">{chase.runsNeeded} runs</b> from{' '}
            {chase.ballsRemaining} balls
          </p>
        )}

        {isLive && liveState && <BallStrip score={liveState} format={format} />}

        {!isLive && description && (
          <span className="mt-3 inline-flex h-[30px] items-center self-start rounded-full bg-primary/10 px-3 text-sm font-bold text-primary">
            {description}
          </span>
        )}

        {!isLive && (topBat || topBowler) && (
          <div className="mt-3 grid grid-cols-2 gap-2">
            {topBat && (
              <div className="flex flex-col gap-0.5 rounded-xl bg-muted/50 p-3">
                <span className="text-xs font-semibold text-muted-foreground">Top bat</span>
                <span className="text-[15px] font-bold">{topBat.name}</span>
                <span className="text-[13px] text-foreground/80">
                  {topBat.runs} off {topBat.balls}
                </span>
              </div>
            )}
            {topBowler && (
              <div className="flex flex-col gap-0.5 rounded-xl bg-muted/50 p-3">
                <span className="text-xs font-semibold text-muted-foreground">Top bowler</span>
                <span className="text-[15px] font-bold">{topBowler.name}</span>
                <span className="text-[13px] text-foreground/80">
                  {topBowler.wickets} for {topBowler.runsConceded}
                </span>
              </div>
            )}
          </div>
        )}
      </button>
    </>
  )
}

// ---------------------------------------------------------------------------
// Netball
// ---------------------------------------------------------------------------
//
// No mock for netball exists in the "Agon redesign" canvas — this reuses
// football's card treatment verbatim (icon badge, colored-square score rows,
// live "LATEST" panel), per James's ask, since netball is structurally the
// same two-side goal-tally sport as football (`NetballScore`/
// `NetballMatchBlock`/`NetballScorersBySide` already mirror their football
// equivalents field-for-field — see those files' own doc comments). The one
// difference from `FootballFeedCardBody`: a netball goal has no assist to
// show, and the progress bar's denominator is the match's own configured
// quarters/length rather football's fixed 90 minutes.

export function NetballFeedCardBody({
  match,
  sideA,
  sideB,
  nameA,
  nameB,
  isLive,
  liveState,
  finishedHeadline,
  finishedGoals,
  finishedPlayers,
  finishedPeriodTimes,
  aWon,
  bWon,
  startsAt,
  onOpen,
}: {
  match: MatchLike
  sideA: MatchSide | undefined
  sideB: MatchSide | undefined
  nameA: string
  nameB: string
  isLive: boolean
  liveState: NetballScore | null
  finishedHeadline?: Record<string, number>
  finishedGoals: NetballGoalEvent[] | null
  finishedPlayers?: ScorePlayers
  finishedPeriodTimes?: Record<string, string>
  aWon?: boolean
  bWon?: boolean
  startsAt: string
  onOpen?: () => void
}) {
  // See `FootballFeedCardBody`'s matching comment — same fabricated
  // "0–0, Full time" bug for a scheduled match, same fix.
  const isScheduled = match.status === 'scheduled'
  const spotsLeftLabel = isScheduled && matchHasUnassignedPlayers(match) ? matchSpotsLeftLabel(match) : undefined
  const goalsForLive = (sideId: string | undefined) =>
    liveState && sideId ? (liveState.score[sideId] ?? 0) : 0
  const goalsA = isLive ? goalsForLive(sideA?.id) : (finishedHeadline?.[sideA?.id ?? ''] ?? 0)
  const goalsB = isLive ? goalsForLive(sideB?.id) : (finishedHeadline?.[sideB?.id ?? ''] ?? 0)
  const aLeading = isLive ? goalsA > goalsB : !!aWon
  const bLeading = isLive ? goalsB > goalsA : !!bWon
  const selfPlay = !!sideA?.team_id && sideA.team_id === sideB?.team_id
  const selfPlayTeamName = selfPlay ? (sideA?.team_name ?? sideDisplayName(sideA) ?? '') : null

  const subtitle = isLive
    ? liveState
      ? `${sportLabel('netball')} · ${netballPhaseLabel(netballPhaseFromState(liveState))}`
      : sportLabel('netball')
    : `${sportLabel('netball')} · ${shortDate(startsAt)}`

  const fmt = netballFormat(match.format)
  const totalMinutes = fmt.num_quarters * fmt.quarter_length_minutes
  const minute = liveState ? netballCurrentMinute(liveState) : null
  const progressPct =
    minute !== null && totalMinutes > 0 ? Math.max(0, Math.min(100, (minute / totalMinutes) * 100)) : null

  const latestGoals = liveState
    ? recentNetballEvents(liveState, 6)
        .filter((e) => e.kind === 'goal' || e.kind === 'two_point_goal')
        .slice(0, 2)
    : []

  return (
    <>
      <CardHeader
        badge={<SportIconBadge sport="netball" />}
        title={match.name}
        subtitle={subtitle}
        locationText={isScheduled ? undefined : match.location?.text}
        live={
          isLive ? (
            <LivePill>{liveState ? netballLiveClockLabel(liveState) : 'LIVE'}</LivePill>
          ) : isScheduled ? (
            <ScheduledPill startsAt={startsAt} />
          ) : undefined
        }
        ranked={match.ranked}
        onOpen={onOpen}
      />

      {selfPlay && selfPlayTeamName && (
        <SelfPlayNote teamName={selfPlayTeamName} nameA={nameA} nameB={nameB} />
      )}

      <button type="button" onClick={onOpen} className="block w-full px-3.5 pb-4 text-left">
        {!isLive && !isScheduled && (
          <p className="mb-1 text-right text-xs font-semibold text-muted-foreground">Full time</p>
        )}
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center gap-3">
            <SideMarkerOrCrest side={sideA} leading={aLeading} selfPlay={selfPlay} />
            <span
              className={cn(
                'flex min-w-0 flex-1 items-center gap-1.5 truncate text-lg',
                isScheduled || aLeading ? 'font-bold' : 'font-medium text-muted-foreground',
              )}
            >
              <SideNameWithHint name={nameA} hint={sideTeamHint(sideA)} />
              {!isLive && !isScheduled && aWon && <WinnerCheck />}
            </span>
            {isScheduled ? (
              <ScheduledSideCount side={sideA} spotsLeftLabel={spotsLeftLabel} />
            ) : (
              <span
                className={cn(
                  'font-display leading-none',
                  aLeading ? 'text-4xl font-extrabold' : 'text-4xl font-extrabold text-muted-foreground',
                )}
              >
                {goalsA}
              </span>
            )}
          </div>
          <div className="flex items-center gap-3">
            <SideMarkerOrCrest side={sideB} leading={bLeading} selfPlay={selfPlay} />
            <span
              className={cn(
                'flex min-w-0 flex-1 items-center gap-1.5 truncate text-lg',
                isScheduled || bLeading ? 'font-bold' : 'font-medium text-muted-foreground',
              )}
            >
              <SideNameWithHint name={nameB} hint={sideTeamHint(sideB)} />
              {!isLive && !isScheduled && bWon && <WinnerCheck />}
            </span>
            {isScheduled ? (
              <ScheduledSideCount side={sideB} spotsLeftLabel={spotsLeftLabel} />
            ) : (
              <span
                className={cn(
                  'font-display leading-none',
                  bLeading ? 'text-4xl font-extrabold' : 'text-4xl font-extrabold text-muted-foreground',
                )}
              >
                {goalsB}
              </span>
            )}
          </div>
        </div>

        {isScheduled && <ScheduledSpotsLeftRow label={spotsLeftLabel} />}
        {isScheduled && <ScheduledInfoRow startsAt={startsAt} location={match.location} />}

        {isLive && progressPct !== null && (
          <div className="mt-3 h-1 overflow-hidden rounded-full bg-muted">
            <div className="h-1 rounded-full bg-destructive" style={{ width: `${progressPct}%` }} />
          </div>
        )}

        {isLive && liveState && latestGoals.length > 0 && (
          <div className="mt-3 flex flex-col gap-2 rounded-xl bg-muted/50 p-3">
            <span className="text-xs font-bold tracking-wide text-muted-foreground">LATEST</span>
            {latestGoals.map((event, i) => {
              const isSideA = event.side_id === sideA?.id
              return (
                <div key={i} className="flex items-center gap-2.5 text-sm">
                  <span className="w-8 shrink-0 font-bold text-muted-foreground">
                    {netballEventClockLabel(event, liveState.period_times)}
                  </span>
                  <span
                    className={cn(
                      'size-2 shrink-0 rounded-[3px]',
                      isSideA ? 'bg-primary' : 'border border-muted-foreground/40 bg-card',
                    )}
                  />
                  <span className="truncate">{describeNetballEvent(event, match, liveState.players)}</span>
                </div>
              )
            })}
          </div>
        )}

        {!isLive && !isScheduled && finishedGoals && (
          <NetballScorersBySide
            goals={finishedGoals}
            match={match}
            players={finishedPlayers}
            periodTimes={finishedPeriodTimes}
            sideA={sideA}
            sideB={sideB}
            className="mt-3 border-t-0 pt-0 text-[13px]"
          />
        )}
      </button>
    </>
  )
}

// ---------------------------------------------------------------------------
// Racket sports — shared bits
// ---------------------------------------------------------------------------
//
// The schema has no explicit format field for these four sports the way
// football/cricket/netball each get a `MatchFormat` — a `Sets` score is just
// per-side games-per-set, with no "singles/doubles" or "best of N" alongside
// it. `racketFormatLabel` infers singles/doubles off roster size (the same
// `player_count` field `sidePlayerCountLabel` reads); "best of N" has no
// equivalent signal to infer from at all, so squash/table_tennis's subtitle
// just omits that segment (the mock's "Best of 5" is presentational, same
// judgment call as dropping its head-to-head footer note).

/** "Singles"/"Doubles" when both sides' roster size agrees on one of those,
 *  else omitted (a still-filling scheduled side, an uneven side count, or
 *  anything bigger than doubles). */
function racketFormatLabel(sideA: MatchSide | undefined, sideB: MatchSide | undefined): string | undefined {
  const a = sideA?.player_count
  const b = sideB?.player_count
  if (!a || !b || a !== b) return undefined
  if (a === 1) return 'Singles'
  if (a === 2) return 'Doubles'
  return undefined
}

/** Which side had the better set/game score at index `i` — `null` on a tie
 *  (a set/game that's tied or not yet played). Drives the per-column
 *  bold-vs-muted styling in both racket-sport bodies below, independent of
 *  who won the match overall (e.g. a set the eventual loser still took). */
function setLeader(setsA: number[], setsB: number[], i: number): 'a' | 'b' | null {
  const a = setsA[i] ?? 0
  const b = setsB[i] ?? 0
  if (a === b) return null
  return a > b ? 'a' : 'b'
}

const SET_COUNT_WORDS = ['zero', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine']

/** "three" for 3, etc. — the feed summary reads "won in three sets", not "won
 *  in 3 sets" (matches the mock's copy). Falls back to the numeral past what
 *  a racket-sport match plausibly runs to. */
function setsCountWord(n: number): string {
  return SET_COUNT_WORDS[n] ?? String(n)
}

// ---------------------------------------------------------------------------
// Tennis / badminton — per-set column layout
// ---------------------------------------------------------------------------
//
// Badminton has no mock of its own in the canvas — it reuses tennis's
// treatment verbatim (per-set columns, winner check, "X won in N sets"
// summary) since it's scored the same way (best-of-N sets to a target score),
// per James's ask; see `isSetsSport` in `lib/sports.ts`, which already
// groups the two together.
//
// While live, tennis also gets the mock's `PTS` column with the current
// game's points. Badminton's current game is already its last column, so it
// has none.

export interface TennisLiveExtras {
  /** The current game's point score per side id, e.g. "30", "40", "AD" —
   *  shown in the `PTS` column badge. */
  points?: Record<string, string>
  /** The side currently serving, for the small dot next to their name. */
  servingSideId?: string
}

export function TennisFeedCardBody({
  match,
  sideA,
  sideB,
  nameA,
  nameB,
  sport,
  unit,
  sets,
  decided,
  aWon,
  bWon,
  isLive,
  live,
  startsAt,
  onOpen,
}: {
  match: MatchLike
  sideA: MatchSide | undefined
  sideB: MatchSide | undefined
  nameA: string
  nameB: string
  sport: MatchType
  /** What each column of `sets` is. */
  unit: 'set' | 'game'
  /** Games per set, or points per game, by side id, live or final.
   *  `null` before any are recorded. */
  sets: Record<string, number[]> | null
  /** How many of `sets` are finished (see `decidedSets`). */
  decided: number
  aWon?: boolean
  bWon?: boolean
  isLive?: boolean
  live?: TennisLiveExtras
  startsAt: string
  onOpen?: () => void
}) {
  const isScheduled = match.status === 'scheduled'
  const setsA = sets?.[sideA?.id ?? ''] ?? []
  const setsB = sets?.[sideB?.id ?? ''] ?? []
  const setCount = Math.max(setsA.length, setsB.length)

  const formatLabel = racketFormatLabel(sideA, sideB)
  const subtitle = [
    sportLabel(sport),
    formatLabel,
    isLive ? (setCount > 0 ? `${unit === 'set' ? 'Set' : 'Game'} ${setCount}` : 'Live') : shortDate(startsAt),
  ]
    .filter(Boolean)
    .join(' · ')

  const winnerName = aWon ? nameA : bWon ? nameB : null

  const scoreRow = (side: MatchSide | undefined, name: string, sets: number[], winner: boolean, mine: 'a' | 'b') => (
    <div className="flex items-center gap-2">
      <RosterAvatar side={side} name={name} />
      <span
        className={cn(
          'flex min-w-0 flex-1 items-center gap-1.5 truncate text-lg',
          winner ? 'font-bold' : 'font-medium text-muted-foreground',
        )}
      >
        <span className={showsPlayerPictures(side) ? 'line-clamp-2 whitespace-normal leading-tight' : 'truncate'}>{name}</span>
        {!isLive && winner && <WinnerCheck />}
        {isLive && live?.servingSideId === side?.id && (
          <span
            className="size-2 shrink-0 rounded-[3px] border border-lime-700 bg-lime-500"
            aria-label="Serving"
          />
        )}
      </span>
      {Array.from({ length: setCount }).map((_, i) => (
        <span
          key={i}
          className={cn(
            'font-display w-7 shrink-0 text-center text-[22px] leading-none',
            setLeader(setsA, setsB, i) === mine ? 'font-extrabold text-foreground' : 'font-semibold text-muted-foreground',
          )}
        >
          {sets[i] ?? '–'}
        </span>
      ))}
      {isLive && live?.points && (
        <span className="flex h-8 w-9 shrink-0 items-center justify-center rounded-lg bg-primary/10 font-display text-lg font-extrabold text-primary">
          {live.points[side?.id ?? ''] ?? ''}
        </span>
      )}
    </div>
  )

  return (
    <>
      <CardHeader
        badge={<SportIconBadge sport={sport} />}
        title={match.name}
        subtitle={subtitle}
        locationText={isScheduled ? undefined : match.location?.text}
        live={
          isLive ? (
            <LivePill>LIVE</LivePill>
          ) : isScheduled ? (
            <ScheduledPill startsAt={startsAt} />
          ) : undefined
        }
        ranked={match.ranked}
        onOpen={onOpen}
      />

      <button type="button" onClick={onOpen} className="block w-full px-3.5 pb-4 text-left">
        {isScheduled ? (
          <div className="flex flex-col gap-2.5">
            <div className="flex items-center gap-2">
              <RosterAvatar side={sideA} name={nameA} />
              <span className="min-w-0 flex-1 truncate text-lg font-bold">{nameA}</span>
            </div>
            <div className="pl-9 text-xs font-bold tracking-wide text-muted-foreground">VS</div>
            <div className="flex items-center gap-2">
              <RosterAvatar side={sideB} name={nameB} />
              <span className="min-w-0 flex-1 truncate text-lg font-bold">{nameB}</span>
            </div>
          </div>
        ) : (
          setCount > 0 && (
            <div className="flex flex-col gap-2">
              <div className="flex items-center gap-2 text-[11px] font-bold tracking-wide text-muted-foreground">
                <span className="min-w-0 flex-1" />
                {Array.from({ length: setCount }).map((_, i) => (
                  <span key={i} className="w-7 shrink-0 text-center">{`${unit === 'set' ? 'S' : 'G'}${i + 1}`}</span>
                ))}
                {isLive && live?.points && <span className="w-9 shrink-0 text-center text-primary">PTS</span>}
              </div>
              {scoreRow(sideA, nameA, setsA, !!aWon, 'a')}
              {scoreRow(sideB, nameB, setsB, !!bWon, 'b')}
            </div>
          )
        )}

        {isScheduled && <ScheduledInfoRow startsAt={startsAt} location={match.location} />}

        {!isLive && !isScheduled && winnerName && decided > 0 && (
          <div className="mt-3 flex items-center gap-2.5">
            {!showsPlayerPictures(sideA) && !showsPlayerPictures(sideB) && (
              <div className="flex">
                <Avatar name={nameA} size="sm" className="border-2 border-card" />
                <Avatar name={nameB} size="sm" className="-ml-2 border-2 border-card" />
              </div>
            )}
            <span className="text-sm text-muted-foreground">
              <b className="font-semibold text-foreground">{winnerName}</b> won in {setsCountWord(decided)} {decided === 1 ? unit : `${unit}s`}
            </span>
          </div>
        )}

      </button>
    </>
  )
}

// ---------------------------------------------------------------------------
// Squash / table_tennis / one-game matches — per-game pill layout
// ---------------------------------------------------------------------------
//
// Table tennis has no mock of its own either — it reuses squash's treatment
// (per-game score pills under the name, a standalone games-won total)
// instead of tennis's per-set columns, since it's traditionally scored the
// same way squash is: short race-to-N games rather than tennis's long
// games-within-a-set structure. Per James's ask; see this file's header
// comment / the PR description for the judgment call in one place.

export function SquashFeedCardBody({
  match,
  sideA,
  sideB,
  nameA,
  nameB,
  sport,
  sets,
  decided,
  headline,
  singleGame,
  aWon,
  bWon,
  isLive,
  startsAt,
  onOpen,
}: {
  match: MatchLike
  sideA: MatchSide | undefined
  sideB: MatchSide | undefined
  nameA: string
  nameB: string
  sport: MatchType
  /** Points per game by side id, live or final. `null` before any are
   *  recorded. */
  sets: Record<string, number[]> | null
  /** How many of `sets` are finished (see `decidedSets`). A filled pill means
   *  the game was won, so any after these get none, however far ahead one
   *  side is. */
  decided: number
  /** Games won per side — the same map `MatchCard`'s generic score box
   *  already derives via `headlineBySide` (a `Sets` score's headline is its
   *  count of sets/games won). */
  headline: Record<string, number | string>
  /** The match is one game, whose points are the headline, so no pills. */
  singleGame?: boolean
  aWon?: boolean
  bWon?: boolean
  isLive?: boolean
  startsAt: string
  onOpen?: () => void
}) {
  const isScheduled = match.status === 'scheduled'
  const setsA = sets?.[sideA?.id ?? ''] ?? []
  const setsB = sets?.[sideB?.id ?? ''] ?? []
  const gameCount = Math.max(setsA.length, setsB.length)
  const subtitle = `${sportLabel(sport)} · ${isLive ? (gameCount > 0 && !singleGame ? `Game ${gameCount}` : 'Live') : shortDate(startsAt)}`

  const gameRow = (
    side: MatchSide | undefined,
    name: string,
    games: number[],
    winner: boolean,
    mine: 'a' | 'b',
  ) => (
    <div className="flex items-center gap-3">
      <RosterAvatar side={side} name={name} />
      <div className="min-w-0 flex-1">
        <span
          className={cn(
            'flex items-center gap-2 truncate text-lg',
            winner ? 'font-bold' : 'font-medium text-muted-foreground',
          )}
        >
          <span className={showsPlayerPictures(side) ? 'line-clamp-2 whitespace-normal leading-tight' : 'truncate'}>{name}</span>
          {winner && <WinnerCheck />}
        </span>
        {!singleGame && games.length > 0 && (
          <div className="mt-1.5 flex flex-wrap gap-1.5">
            {games.map((v, i) => (
              <span
                key={i}
                className={cn(
                  'flex h-[26px] min-w-[30px] shrink-0 items-center justify-center rounded-lg px-1 text-[13px] font-bold',
                  i < decided && setLeader(setsA, setsB, i) === mine
                    ? 'bg-foreground text-background'
                    : 'bg-muted text-muted-foreground',
                )}
              >
                {v}
              </span>
            ))}
          </div>
        )}
      </div>
      <span
        className={cn(
          'font-display shrink-0 text-4xl font-extrabold leading-none',
          winner ? 'text-foreground' : 'text-muted-foreground',
        )}
      >
        {headline[side?.id ?? ''] ?? 0}
      </span>
    </div>
  )

  return (
    <>
      <CardHeader
        badge={<SportIconBadge sport={sport} />}
        title={match.name}
        subtitle={subtitle}
        locationText={isScheduled ? undefined : match.location?.text}
        live={isLive ? <LivePill>LIVE</LivePill> : isScheduled ? <ScheduledPill startsAt={startsAt} /> : undefined}
        ranked={match.ranked}
        onOpen={onOpen}
      />

      <button type="button" onClick={onOpen} className="block w-full px-3.5 pb-4 text-left">
        {isScheduled ? (
          <div className="flex flex-col gap-2.5">
            <div className="flex items-center gap-2">
              <RosterAvatar side={sideA} name={nameA} />
              <span className="min-w-0 flex-1 truncate text-lg font-bold">{nameA}</span>
            </div>
            <div className="pl-9 text-xs font-bold tracking-wide text-muted-foreground">VS</div>
            <div className="flex items-center gap-2">
              <RosterAvatar side={sideB} name={nameB} />
              <span className="min-w-0 flex-1 truncate text-lg font-bold">{nameB}</span>
            </div>
          </div>
        ) : (
          gameCount > 0 && (
            <div className="flex flex-col gap-3.5">
              {gameRow(sideA, nameA, setsA, !!aWon, 'a')}
              <div className="h-px bg-border" />
              {gameRow(sideB, nameB, setsB, !!bWon, 'b')}
            </div>
          )
        )}

        {isScheduled && <ScheduledInfoRow startsAt={startsAt} location={match.location} />}
      </button>
    </>
  )
}

/** "1st"/"2nd"/"3rd"/"4th" — for the live cricket subtitle's innings ordinal
 *  (small enough here that pulling in a general-purpose ordinal formatter
 *  isn't worth it — cricket never has more than a handful of innings). */
function ordinal(n: number): string {
  if (n % 10 === 1 && n % 100 !== 11) return `${n}st`
  if (n % 10 === 2 && n % 100 !== 12) return `${n}nd`
  if (n % 10 === 3 && n % 100 !== 13) return `${n}rd`
  return `${n}th`
}
