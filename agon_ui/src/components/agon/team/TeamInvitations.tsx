import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { X } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import { respondToInvitation } from '@/lib/invitations'
import type { components } from '@/types/api'
import { Avatar } from '@/components/agon/Avatar'
import { InvitationResponseDialog } from '@/components/agon/InvitationResponseDialog'
import { Button } from '@/components/ui/button'

type InvitationDetail = components['schemas']['InvitationDetail']
type InvitationTeamContext = components['schemas']['InvitationTeamContext']

interface PendingTeamInvite {
  invitationId: string
  team: InvitationTeamContext
}

/**
 * The viewer's pending team invitations (`GET /users/me/invitations`,
 * `status=pending`, team ones only), each with Join / Decline. Renders
 * nothing when there are none. Accepting refreshes "Your teams".
 */
export function TeamInvitations() {
  const queryClient = useQueryClient()
  const invites = useQuery({
    queryKey: ['my-invitations', 'pending'],
    retry: false,
    queryFn: async (): Promise<InvitationDetail[]> => {
      const { data, error } = await fetchClient.GET('/users/me/invitations', {
        params: { query: { status: 'pending', limit: 50 } },
      })
      if (error || !data) throw new Error('Failed to load invitations')
      return data.items
    },
  })
  const [responding, setResponding] = useState<{
    invite: PendingTeamInvite
    action: 'accept' | 'decline'
  } | null>(null)

  const teamInvites: PendingTeamInvite[] = (invites.data ?? []).flatMap((d) =>
    d.context.type === 'Team' ? [{ invitationId: d.invitation.id, team: d.context }] : [],
  )
  if (teamInvites.length === 0) return null

  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ['my-invitations'] })
    queryClient.invalidateQueries({ queryKey: ['my-teams'] })
    queryClient.invalidateQueries({ queryKey: ['notifications'] })
    queryClient.invalidateQueries({ queryKey: ['notifications-unread-count'] })
  }

  return (
    <>
      <section aria-label="Invitations" className="flex flex-col gap-2">
        {teamInvites.map((invite) => (
          <div
            key={invite.invitationId}
            className="flex items-center gap-3 rounded-[20px] border border-banner-tint-border bg-banner-tint px-4 py-3.5"
          >
            <Avatar
              name={invite.team.team_name}
              size="lg"
              className="size-11 rounded-[14px] text-sm"
              imagePx={44}
            />
            <div className="min-w-0 flex-1">
              <div className="truncate text-sm font-bold">
                {invite.team.team_name} invited you
              </div>
              <div className="text-xs text-banner-tint-muted-foreground">Team invitation</div>
            </div>
            <Button
              shape="pill"
              size="sm"
              onClick={() => setResponding({ invite, action: 'accept' })}
            >
              Join
            </Button>
            <Button
              variant="outline"
              size="icon"
              className="size-9 shrink-0 rounded-full"
              aria-label={`Decline ${invite.team.team_name}`}
              onClick={() => setResponding({ invite, action: 'decline' })}
            >
              <X className="size-4" />
            </Button>
          </div>
        ))}
      </section>

      <InvitationResponseDialog
        open={responding !== null}
        onOpenChange={(open) => !open && setResponding(null)}
        action={responding?.action ?? null}
        name={responding?.invite.team.team_name ?? ''}
        suffix=" as a member"
        respond={async (response) => {
          if (!responding) return
          await respondToInvitation(responding.invite.invitationId, response)
        }}
        onSuccess={() => {
          setResponding(null)
          refresh()
        }}
      />
    </>
  )
}
