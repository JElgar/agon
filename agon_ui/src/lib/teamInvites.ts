import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'

type TeamInvite = components['schemas']['TeamInvite']

/** What a team invite is to, in words: "play in Cup tie" or "enter Club cup". */
export function teamInviteTargetLabel(invite: TeamInvite): string {
  return invite.target.type === 'MatchSide'
    ? `play in ${invite.target.match_name}`
    : `enter ${invite.target.tournament_name}`
}

/** Where a team invite's match or tournament lives. */
export function teamInviteTargetHref(invite: TeamInvite): string {
  return invite.target.type === 'MatchSide'
    ? `/matches/${invite.target.match_id}`
    : `/tournaments/${invite.target.tournament_id}`
}

/** A team's invites to matches and tournaments (`GET /teams/{id}/invites`),
 *  newest first. Only a team owner/admin may read them. */
export function useTeamInvites(teamId: string | undefined, enabled = true) {
  return useQuery({
    queryKey: ['team', teamId, 'invites'],
    enabled: !!teamId && enabled,
    queryFn: async (): Promise<TeamInvite[]> => {
      const { data, error } = await fetchClient.GET('/teams/{team_id}/invites', {
        params: { path: { team_id: teamId! }, query: { limit: 50 } },
      })
      if (error || !data) throw new Error('Could not load the invites')
      return data.items
    },
  })
}

/** Accept or decline one invite, as the team. */
export function useAnswerTeamInvite(teamId: string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: async ({ id, accept }: { id: string; accept: boolean }) => {
      const path = { params: { path: { invite_id: id } } }
      const { error } = accept
        ? await fetchClient.POST('/team-invites/{invite_id}/accept', path)
        : await fetchClient.POST('/team-invites/{invite_id}/decline', path)
      if (error) throw new Error(typeof error === 'string' ? error : 'Could not answer the invite')
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['team', teamId] }),
  })
}
