import { useInfiniteQuery, useQuery } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { useCurrentUserId } from '@/hooks/useCurrentUserId'

type Team = components['schemas']['Team']
type TeamMemberPage = components['schemas']['TeamMemberPage']
type TeamRole = components['schemas']['TeamRole']

/** Member page size. The API caps at 50. */
const MEMBER_PAGE_SIZE = 50

/**
 * A team and the viewer's place in it, shared by the team page and its
 * sub-pages (matches, leaderboard, competitions, squad, settings): the team
 * (`GET /teams/{id}`), its members (`GET /teams/{id}/members`, paginated;
 * the query keys match what the rest of the app invalidates), and the
 * viewer's role from those members.
 *
 * `myRole` only sees pages fetched so far — the first 50 members until
 * "Load more" is used, which covers any squad-sized team.
 */
export function useTeamContext(teamId: string | undefined) {
  const currentUserId = useCurrentUserId()

  const teamQuery = useQuery({
    queryKey: ['team', teamId],
    enabled: !!teamId,
    queryFn: async (): Promise<Team> => {
      const { data, error } = await fetchClient.GET('/teams/{team_id}', {
        params: { path: { team_id: teamId! } },
      })
      if (error || !data) throw new Error('Failed to load team')
      return data
    },
  })

  const membersQuery = useInfiniteQuery({
    queryKey: ['team-members', teamId],
    enabled: !!teamId,
    initialPageParam: undefined as string | undefined,
    queryFn: async ({ pageParam }): Promise<TeamMemberPage> => {
      const { data, error } = await fetchClient.GET('/teams/{team_id}/members', {
        params: {
          path: { team_id: teamId! },
          query: { cursor: pageParam, limit: MEMBER_PAGE_SIZE },
        },
      })
      if (error || !data) throw new Error('Failed to load members')
      return data
    },
    getNextPageParam: (lastPage) => lastPage.next_cursor ?? undefined,
  })

  const members = (membersQuery.data?.pages ?? []).flatMap((page) => page.items)
  const myMembership = members.find(
    (m) => m.member.type === 'User' && m.member.user_id === currentUserId,
  )
  // A pending invitee isn't on the team yet.
  const myRole: TeamRole | undefined =
    myMembership && myMembership.member.invitation?.status !== 'pending'
      ? myMembership.role
      : undefined
  const team = teamQuery.data
  // A teamless tournament's squad only exists inside its tournament: it's
  // managed from there and can't be edited, joined, left or followed here.
  const tournamentId = team?.tournament_id ?? null
  const isOwner = !tournamentId && myRole === 'owner'
  const canManage = !tournamentId && (isOwner || myRole === 'admin')
  /** Accepted members, for counts. */
  const activeMembers = members.filter((m) => m.member.invitation?.status !== 'pending')

  return {
    teamQuery,
    team,
    membersQuery,
    members,
    activeMembers,
    myRole,
    isOwner,
    canManage,
    tournamentId,
    currentUserId,
  }
}
