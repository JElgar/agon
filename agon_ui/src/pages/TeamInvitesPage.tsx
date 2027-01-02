import { useQuery } from '@tanstack/react-query'
import { useNavigate, useParams } from 'react-router-dom'
import { ChevronLeft } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import { Button } from '@/components/ui/button'
import { CARD, FormSection } from '@/components/agon/logmatch/parts'
import { TeamInviteInboxRow } from '@/components/agon/TeamInvites'
import { useAnswerTeamInvite, useTeamInvites } from '@/lib/teamInvites'

/**
 * A team's invites inbox: matches that want the team as a side and
 * tournaments that want it entered. Any owner/admin of the team answers.
 */
export function TeamInvitesPage() {
  const { teamId } = useParams<{ teamId: string }>()
  const navigate = useNavigate()
  const teamQuery = useQuery({
    queryKey: ['team', teamId],
    enabled: !!teamId,
    queryFn: async () => {
      const { data, error } = await fetchClient.GET('/teams/{team_id}', {
        params: { path: { team_id: teamId! } },
      })
      if (error || !data) throw new Error('Could not load this team')
      return data
    },
  })
  const invites = useTeamInvites(teamId)
  const answer = useAnswerTeamInvite(teamId ?? '')

  const all = invites.data ?? []
  const pending = all.filter((i) => i.status === 'pending')
  const answered = all.filter((i) => i.status !== 'pending')

  return (
    <div className="mx-auto flex w-full max-w-xl flex-col gap-4 md:max-w-2xl">
      <div className="flex items-center gap-1">
        <Button
          variant="ghost"
          size="icon"
          className="-ml-2"
          aria-label="Back"
          onClick={() => navigate(teamId ? `/teams/${teamId}` : '/teams')}
        >
          <ChevronLeft className="size-5" />
        </Button>
        <div className="min-w-0">
          <h1 className="font-display text-xl font-extrabold md:text-2xl">Invites</h1>
          {teamQuery.data && (
            <p className="truncate text-sm text-muted-foreground">{teamQuery.data.name}</p>
          )}
        </div>
      </div>

      {invites.isError && (
        <p className="rounded-lg border p-3 text-sm text-muted-foreground">
          Only the team's owner and admins can see its invites.
        </p>
      )}
      {invites.isLoading && (
        <div className="h-28 animate-pulse rounded-2xl border bg-card" aria-hidden />
      )}

      {invites.data && (
        <>
          <FormSection title={`Waiting on you (${pending.length})`}>
            <div className={CARD}>
              {pending.length === 0 && (
                <p className="py-2 text-center text-sm text-muted-foreground">
                  No invites waiting.
                </p>
              )}
              {pending.map((invite) => (
                <TeamInviteInboxRow
                  key={invite.id}
                  invite={invite}
                  busy={answer.isPending}
                  onAnswer={(accept) => answer.mutate({ id: invite.id, accept })}
                />
              ))}
              {answer.isError && (
                <p className="text-sm text-destructive">{answer.error.message}</p>
              )}
            </div>
          </FormSection>
          {answered.length > 0 && (
            <FormSection title="Earlier">
              <div className={CARD}>
                {answered.map((invite) => (
                  <TeamInviteInboxRow
                    key={invite.id}
                    invite={invite}
                    busy={false}
                    onAnswer={() => {}}
                  />
                ))}
              </div>
            </FormSection>
          )}
        </>
      )}
    </div>
  )
}
