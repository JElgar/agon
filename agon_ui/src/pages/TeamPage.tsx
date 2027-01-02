import { useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router-dom'
import { ChevronLeft, Flame, Plus, Settings, Trophy, UserPlus } from 'lucide-react'
import type { components } from '@/types/api'
import { Avatar } from '@/components/agon/Avatar'
import { TeamFollowButton } from '@/components/agon/TeamFollowButton'
import { InviteToTeamDialog } from '@/components/agon/InviteToTeamDialog'
import { LastTenChart } from '@/components/agon/team/LastTenChart'
import { LeaderboardTable } from '@/components/agon/team/LeaderboardTable'
import { TeamCompetitions } from '@/components/agon/team/TeamCompetitions'
import { TeamForm } from '@/components/agon/team/TeamForm'
import { TeamInviteBanner } from '@/components/agon/team/TeamInviteBanner'
import { TeamInvitesBanner } from '@/components/agon/TeamInvites'
import { TeamNextUp } from '@/components/agon/team/TeamNextUp'
import { TeamRecordCard } from '@/components/agon/team/TeamRecordCard'
import { TeamTopPerformers } from '@/components/agon/team/TeamTopPerformers'
import { SeeAll, Section } from '@/components/agon/team/TeamUi'
import { SportPills } from '@/components/agon/team/SportPills'
import { Button } from '@/components/ui/button'
import { useTeamContext } from '@/hooks/useTeamContext'
import { sportLabel, sportTint, type MatchType } from '@/lib/sports'
import { useTeamLeaderboard } from '@/lib/teamLeaderboard'
import { useTeamSummary, type TeamOutcome } from '@/lib/teamSummary'

type Team = components['schemas']['Team']
type TeamSummary = components['schemas']['TeamSummary']
type TeamLeaderboard = components['schemas']['TeamLeaderboard']

/** Leaderboard rows on the overview card. */
const LEADERBOARD_PREVIEW = 5

/**
 * A team's page: one scrolling overview (no tabs), per the Teams page
 * design.
 *
 * - Header: back, a settings gear for owners and admins, the crest, name,
 *   the sports it plays, followers and a members count that opens the
 *   squad. Then "+ New match" and "Invite" for members (Invite for owners
 *   and admins only), or Follow for everyone else.
 * - Standard layout: form and streak, a sport switcher, the record (with
 *   "See all N matches"), competitions, top performers, a leaderboard
 *   preview, next up and the last 10 results.
 * - Squad-games layout (`TeamSummary.layout === 'squad'`, a team that
 *   mostly plays itself): top performers, leaderboard, next up, then
 *   competitions with "All N matches". No record, form or last 10, since
 *   in-house games have no team result.
 *
 * Everything below the header comes from the team summary and leaderboard
 * for the selected sport. Members, settings, matches and the full
 * leaderboard have their own pages.
 */
export function TeamPage() {
  const { teamId } = useParams()
  const ctx = useTeamContext(teamId)

  const summaryQuery = useTeamSummary(teamId)
  const [pickedSport, setPickedSport] = useState<MatchType>()
  const sportSummaryQuery = useTeamSummary(teamId, pickedSport)
  const sport = pickedSport ?? summaryQuery.data?.sport
  const sports = summaryQuery.data?.sports ?? []
  const summary = sportSummaryQuery.data
  const leaderboard = useTeamLeaderboard(teamId, { sport }).data

  if (ctx.teamQuery.isLoading) return <TeamSkeleton />
  if (ctx.teamQuery.isError || !ctx.team) {
    return (
      <div className="py-16 text-center">
        <p className="mb-4 text-muted-foreground">Couldn't load this team.</p>
        <Button variant="outline" shape="pill" onClick={() => ctx.teamQuery.refetch()}>
          Retry
        </Button>
      </div>
    )
  }

  const team = ctx.team
  const squadLayout = summaryQuery.data?.layout === 'squad'
  // League + cup + friendly, plus squad games: every match the team played.
  const matchCount = summary ? summary.record.played + summary.squad.games : 0
  const matchesLink = `/teams/${team.id}/matches${sport ? `?sport=${sport}` : ''}`
  const switcher = sports.length > 1 && (
    <SportPills sports={sports} value={sport} onChange={setPickedSport} />
  )
  const performers = leaderboard && <TeamTopPerformers leaderboard={leaderboard} />
  const board = leaderboard && leaderboard.rows.length > 0 && (
    <LeaderboardPreview team={team} leaderboard={leaderboard} />
  )
  const nextUp = summary?.next_match && <TeamNextUp team={team} next={summary.next_match} />

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-[18px] md:max-w-4xl md:gap-6">
      <TeamHeader team={team} ctx={ctx} sports={sports} />

      <TeamInviteBanner
        teamId={team.id}
        name={team.name}
        members={ctx.members}
        currentUserId={ctx.currentUserId}
      />

      {ctx.canManage && <TeamInvitesBanner teamId={team.id} />}

      {summaryQuery.isLoading ? (
        <div className="h-56 animate-pulse rounded-[20px] bg-card" aria-hidden />
      ) : squadLayout ? (
        <div className="flex flex-col gap-[18px] md:grid md:grid-cols-2 md:items-start md:gap-6">
          <div className="flex flex-col gap-[18px]">
            {switcher}
            {performers}
            {board}
          </div>
          <div className="flex flex-col gap-[18px]">
            {nextUp}
            <TeamCompetitions
              teamId={team.id}
              summary={summary}
              action={
                matchCount > 0 && <SeeAll to={matchesLink}>All {matchCount} matches ›</SeeAll>
              }
            />
          </div>
        </div>
      ) : (
        <div className="flex flex-col gap-[18px] md:grid md:grid-cols-2 md:items-start md:gap-6">
          <div className="flex flex-col gap-[18px]">
            {summary && <FormAndStreak summary={summary} />}
            {switcher}
            {summary && (
              <TeamRecordCard
                summary={summary}
                seeAll={matchCount > 0 ? { to: matchesLink, count: matchCount } : undefined}
              />
            )}
            <TeamCompetitions teamId={team.id} summary={summary} />
          </div>
          <div className="flex flex-col gap-[18px]">
            {performers}
            {board}
            {nextUp}
            {summary && <LastTenChart results={summary.recent_results} />}
          </div>
        </div>
      )}
    </div>
  )
}

type TeamCtx = ReturnType<typeof useTeamContext>

/** Back + settings, crest/name/sports/counts, then the team actions. */
function TeamHeader({
  team,
  ctx,
  sports,
}: {
  team: Team
  ctx: TeamCtx
  sports: MatchType[]
}) {
  const navigate = useNavigate()
  const memberCount = `${ctx.activeMembers.length}${ctx.membersQuery.hasNextPage ? '+' : ''}`
  const existingUserIds = ctx.members
    .map((m) => (m.member.type === 'User' ? m.member.user_id : null))
    .filter((id): id is string => id !== null)

  return (
    <>
      <div className="flex items-center justify-between">
        <Button
          variant="ghost"
          size="icon"
          className="size-11 rounded-full"
          aria-label="Back"
          onClick={() => navigate(-1)}
        >
          <ChevronLeft className="size-5" />
        </Button>
        {ctx.canManage && (
          <Button
            asChild
            variant="outline"
            size="icon"
            className="size-11 rounded-full bg-card"
            aria-label="Team settings"
          >
            <Link to={`/teams/${team.id}/settings`}>
              <Settings className="size-5" />
            </Link>
          </Button>
        )}
      </div>

      <div className="flex items-center gap-4">
        <Avatar
          name={team.name}
          imageUrl={team.logo?.image_url}
          size="xl"
          className="size-[76px] rounded-[20px] text-2xl"
          imagePx={76}
        />
        <div className="flex min-w-0 flex-col gap-[5px]">
          <h1 className="font-display text-2xl leading-tight font-extrabold md:text-3xl">
            {team.name}
          </h1>
          {sports.length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {sports.map((s) => {
                const tint = sportTint(s)
                return (
                  <span
                    key={s}
                    className="rounded-full px-2.5 py-0.5 text-xs font-semibold"
                    style={{ background: tint.bg, color: tint.fg }}
                  >
                    {sportLabel(s)}
                  </span>
                )
              })}
            </div>
          )}
          <p className="text-[13px] text-muted-foreground">
            {ctx.tournamentId ? (
              'Tournament squad · '
            ) : (
              <>
                <b className="text-foreground">{team.follower_count.toLocaleString()}</b>{' '}
                {team.follower_count === 1 ? 'follower' : 'followers'} ·{' '}
              </>
            )}
            <Link
              to={`/teams/${team.id}/squad`}
              className="underline underline-offset-2 hover:text-foreground"
            >
              <b className="text-foreground">{memberCount}</b>{' '}
              {ctx.activeMembers.length === 1 ? 'member' : 'members'}
            </Link>
          </p>
        </div>
      </div>

      {/* A squad links back to its tournament. Members get New match (and,
          for owners and admins, Invite); everyone else can follow. */}
      <div className="flex gap-2">
        {ctx.tournamentId ? (
          <Button
            variant="outline"
            className="h-11 flex-1 gap-2 rounded-2xl"
            onClick={() => navigate(`/tournaments/${ctx.tournamentId}`)}
          >
            <Trophy className="size-4" />
            View tournament
          </Button>
        ) : ctx.myRole ? (
          <>
            <Button
              className="h-11 flex-1 gap-2 rounded-2xl"
              onClick={() => navigate(`/matches/new?team=${team.id}`)}
            >
              <Plus className="size-4" />
              New match
            </Button>
            {ctx.canManage && (
              <InviteToTeamDialog teamId={team.id} excludeUserIds={existingUserIds}>
                <Button variant="outline" className="h-11 flex-1 gap-2 rounded-2xl bg-card">
                  <UserPlus className="size-4" />
                  Invite
                </Button>
              </InviteToTeamDialog>
            )}
          </>
        ) : (
          <TeamFollowButton
            teamId={team.id}
            isFollowing={team.is_followed_by_me}
            shape="pill"
            className="h-11 flex-1"
          />
        )}
      </div>
    </>
  )
}

/** The last five results as large badges, beside the current streak. */
function FormAndStreak({ summary }: { summary: TeamSummary }) {
  if (summary.recent_results.length === 0) return null
  const streak = summary.streak
  const streakWord: Record<TeamOutcome, string> = {
    won: 'win streak',
    drawn: 'draws in a row',
    lost: 'losses in a row',
  }
  return (
    <div className="flex items-center justify-between rounded-[20px] border bg-card px-4 py-3">
      <div className="flex flex-col gap-1.5">
        <span className="text-[11px] font-bold tracking-wider text-muted-foreground">FORM</span>
        <TeamForm results={summary.recent_results} size="lg" />
      </div>
      {streak && streak.count > 1 && (
        <div className="flex items-center gap-2 rounded-2xl bg-banner-tint px-3 py-2">
          <Flame className="size-5 text-primary" />
          <div>
            <div className="font-display text-lg leading-none font-extrabold">{streak.count}</div>
            <div className="text-xs text-muted-foreground">{streakWord[streak.outcome]}</div>
          </div>
        </div>
      )}
    </div>
  )
}

/** The leaderboard's top five, with "See all ›" to the full board. */
function LeaderboardPreview({
  team,
  leaderboard,
}: {
  team: Team
  leaderboard: TeamLeaderboard
}) {
  return (
    <Section
      title="Leaderboard"
      action={<SeeAll to={`/teams/${team.id}/leaderboard?sport=${leaderboard.sport}`} />}
    >
      <div className="overflow-hidden rounded-[20px] border bg-card">
        <LeaderboardTable leaderboard={leaderboard} limit={LEADERBOARD_PREVIEW} />
      </div>
    </Section>
  )
}

/** Placeholder while the team loads. */
function TeamSkeleton() {
  return (
    <div className="mx-auto flex max-w-xl flex-col gap-6 md:max-w-4xl">
      <div className="flex items-center gap-4 pt-14">
        <div className="size-[76px] animate-pulse rounded-[20px] bg-card" aria-hidden />
        <div className="h-6 w-40 animate-pulse rounded bg-card" aria-hidden />
      </div>
      <div className="h-11 animate-pulse rounded-2xl bg-card" aria-hidden />
      <div className="h-56 animate-pulse rounded-[20px] bg-card" aria-hidden />
    </div>
  )
}
