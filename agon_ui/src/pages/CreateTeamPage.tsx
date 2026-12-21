import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { ImageUploadField } from '@/components/agon/ImageUploadField'
import { PlayerSideEditor, type TaggedPlayer } from '@/components/agon/PlayerSideEditor'
import { SubpageHeader } from '@/components/agon/team/TeamUi'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { useCurrentUserId } from '@/hooks/useCurrentUserId'

type Team = components['schemas']['Team']

/**
 * Create a team (artboard 7): logo, name, and optional teammates to
 * invite (as members, or all as admins). Opens the new team's page on
 * success. Reached from "Create" on the Teams tab.
 *
 * The design's "Sports you play" picker isn't here: a team's sports are
 * the ones it has played (see the team page), not a stored setting.
 */
export function CreateTeamPage() {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const currentUserId = useCurrentUserId()
  const [name, setName] = useState('')
  const [assetId, setAssetId] = useState<string | null>(null)
  const [invitees, setInvitees] = useState<TaggedPlayer[]>([])
  const [inviteAsAdmin, setInviteAsAdmin] = useState(false)
  const canSave = name.trim() !== ''

  const create = useMutation({
    mutationFn: async (): Promise<Team> => {
      const body: components['schemas']['CreateTeamInput'] = {
        name: name.trim(),
        logo_asset_id: assetId ?? undefined,
        invited_user_ids: invitees.filter((p) => p.kind === 'user').map((p) => p.id),
        invited_external_names: invitees.filter((p) => p.kind === 'external').map((p) => p.name),
        invited_role: inviteAsAdmin ? 'admin' : undefined,
      }
      const { data, error } = await fetchClient.POST('/teams', { body })
      if (error || !data) throw new Error('Could not create team')
      return data
    },
    onSuccess: (team) => {
      queryClient.invalidateQueries({ queryKey: ['my-teams'] })
      navigate(`/teams/${team.id}`, { replace: true })
    },
  })

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-5">
      <SubpageHeader backLabel="Cancel" title="Create a team" />

      <div className="flex flex-col gap-1.5">
        <Label>Team logo</Label>
        <ImageUploadField
          purpose="team_logo"
          shape="circle"
          label="Add a team logo"
          onUploaded={setAssetId}
        />
        <p className="text-xs text-muted-foreground">Optional · initials are used until you add one</p>
      </div>

      <div className="flex flex-col gap-1.5">
        <Label htmlFor="create-team-name">Team name</Label>
        <Input
          id="create-team-name"
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="e.g. Kent CC"
          autoFocus
          className="h-11 bg-card"
          onKeyDown={(e) => {
            if (e.key === 'Enter' && canSave) create.mutate()
          }}
        />
      </div>

      <div className="flex flex-col gap-1.5">
        <Label>
          Invite teammates <span className="font-normal text-muted-foreground">(optional)</span>
        </Label>
        <PlayerSideEditor
          title="Members"
          searchPlaceholder="Add a teammate…"
          players={invitees}
          onChange={setInvitees}
          currentUserId={currentUserId}
        />
        {invitees.length > 0 && (
          <div className="flex items-center justify-between gap-3 rounded-[20px] border bg-card px-4 py-3">
            <div>
              <Label htmlFor="invite-as-admin" className="text-sm">
                Invite as admin
              </Label>
              <p className="text-xs text-muted-foreground">
                Everyone tagged above can manage the team, not just view it.
              </p>
            </div>
            <Switch id="invite-as-admin" checked={inviteAsAdmin} onCheckedChange={setInviteAsAdmin} />
          </div>
        )}
      </div>

      {create.isError && <p className="text-sm text-destructive">Could not create team. Try again.</p>}

      <Button
        className="h-12 rounded-2xl text-[15px]"
        disabled={create.isPending || !canSave}
        onClick={() => create.mutate()}
      >
        {create.isPending ? 'Creating…' : 'Create team'}
      </Button>
    </div>
  )
}
