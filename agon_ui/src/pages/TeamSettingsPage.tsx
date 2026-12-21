import { useState, type ReactNode } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from 'react-router-dom'
import { ChevronRight } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { Avatar } from '@/components/agon/Avatar'
import { DeleteTeamDialog } from '@/components/agon/DeleteTeamDialog'
import { ImageUploadField } from '@/components/agon/ImageUploadField'
import { InviteToTeamDialog } from '@/components/agon/InviteToTeamDialog'
import { PromoteToOwnerDialog } from '@/components/agon/PromoteToOwnerDialog'
import { SubpageHeader } from '@/components/agon/team/TeamUi'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { useTeamContext } from '@/hooks/useTeamContext'
import { memberAvatarUrl, memberName } from '@/lib/members'

type Team = components['schemas']['Team']
type TeamMember = components['schemas']['TeamMember']

/**
 * Team settings for owners and admins, reached from the gear on the team
 * page (replaces the old Edit dialog): the team's profile (logo and name),
 * members and roles (opens the squad) and inviting, and a danger zone —
 * transfer ownership and delete, both owner only.
 *
 * Not here yet, though the design has them: the team's sports (the team
 * page shows the sports it has played), an invite link (a team's
 * `invite_token` has no join route yet) and a members-join default (each
 * match sets team joining itself).
 */
export function TeamSettingsPage() {
  const { teamId } = useParams()
  const navigate = useNavigate()
  const ctx = useTeamContext(teamId)
  const team = ctx.team

  if (ctx.teamQuery.isLoading || ctx.membersQuery.isLoading) {
    return <div className="mx-auto h-64 max-w-xl animate-pulse rounded-[20px] bg-card" aria-hidden />
  }
  if (!team) return null
  if (!ctx.canManage) {
    return (
      <div className="mx-auto flex max-w-xl flex-col gap-4">
        <SubpageHeader backTo={`/teams/${teamId}`} title="Team settings" />
        <p className="rounded-[20px] border bg-card px-4 py-6 text-center text-sm text-muted-foreground">
          Only the team's owner and admins can change its settings.
        </p>
      </div>
    )
  }

  const admins = ctx.activeMembers.filter((m) => m.role === 'admin').length
  const existingUserIds = ctx.members
    .map((m) => (m.member.type === 'User' ? m.member.user_id : null))
    .filter((id): id is string => id !== null)

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-5">
      <SubpageHeader
        backTo={`/teams/${teamId}`}
        title="Team settings"
        subtitle={`${team.name} · owners and admins`}
      />

      <Group title="PROFILE">
        <ProfileForm team={team} />
      </Group>

      <Group title="MEMBERS">
        <div className="flex flex-col divide-y">
          <Row to={`/teams/${team.id}/squad`}>
            <span className="min-w-0 flex-1">
              <span className="block text-[15px] font-semibold">Members &amp; roles</span>
              <span className="block text-xs text-muted-foreground">
                {ctx.activeMembers.length} members · 1 owner · {admins}{' '}
                {admins === 1 ? 'admin' : 'admins'}
              </span>
            </span>
          </Row>
          <InviteToTeamDialog teamId={team.id} excludeUserIds={existingUserIds}>
            <button type="button" className="flex items-center gap-3 px-4 py-3.5 text-left hover:bg-accent/40">
              <span className="flex-1 text-[15px] font-semibold">Invite people</span>
              <ChevronRight className="size-4 text-muted-foreground" />
            </button>
          </InviteToTeamDialog>
        </div>
      </Group>

      {ctx.isOwner && (
        <Group title="DANGER ZONE">
          <div className="flex flex-col divide-y">
            <TransferOwnership team={team} members={ctx.activeMembers} />
            <DeleteTeamDialog
              teamId={team.id}
              teamName={team.name}
              onDeleted={() => navigate('/teams')}
            >
              <button
                type="button"
                className="px-4 py-3.5 text-left text-[15px] font-semibold text-destructive hover:bg-destructive/10"
              >
                Delete team
              </button>
            </DeleteTeamDialog>
          </div>
        </Group>
      )}
    </div>
  )
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <h2 className="px-1 text-[11px] font-bold tracking-wider text-muted-foreground">{title}</h2>
      <div className="overflow-hidden rounded-[20px] border bg-card">{children}</div>
    </section>
  )
}

function Row({ to, children }: { to: string; children: ReactNode }) {
  return (
    <Link to={to} className="flex items-center gap-3 px-4 py-3.5 hover:bg-accent/40">
      {children}
      <ChevronRight className="size-4 shrink-0 text-muted-foreground" />
    </Link>
  )
}

/** Logo and name, saved with `PATCH /teams/{id}`. */
function ProfileForm({ team }: { team: Team }) {
  const queryClient = useQueryClient()
  const [name, setName] = useState(team.name)
  const [assetId, setAssetId] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const [status, setStatus] = useState<'saved' | 'error' | null>(null)
  const dirty = name.trim() !== team.name || !!assetId
  const canSave = name.trim() !== '' && dirty

  const save = async () => {
    setSaving(true)
    setStatus(null)
    try {
      const body: components['schemas']['UpdateTeamInput'] = { name: name.trim() }
      if (assetId) body.logo_asset_id = assetId
      const { error } = await fetchClient.PATCH('/teams/{team_id}', {
        params: { path: { team_id: team.id } },
        body,
      })
      if (error) throw new Error('save failed')
      await queryClient.invalidateQueries({ queryKey: ['team', team.id] })
      await queryClient.invalidateQueries({ queryKey: ['my-teams'] })
      setAssetId(null)
      setStatus('saved')
    } catch {
      setStatus('error')
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="flex flex-col gap-4 p-4">
      <div className="flex flex-col gap-1.5">
        <Label>Team logo</Label>
        <ImageUploadField
          purpose="team_logo"
          shape="circle"
          label="Change logo"
          initialUrl={team.logo?.image_url}
          onUploaded={setAssetId}
        />
      </div>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="team-settings-name">Team name</Label>
        <Input
          id="team-settings-name"
          value={name}
          onChange={(e) => {
            setName(e.target.value)
            setStatus(null)
          }}
          placeholder="Team name"
        />
      </div>
      {status === 'error' && (
        <p className="text-sm text-destructive">Could not save this team. Try again.</p>
      )}
      <div className="flex items-center gap-3">
        <Button className="rounded-2xl" disabled={saving || !canSave} onClick={save}>
          {saving ? 'Saving…' : 'Save changes'}
        </Button>
        {status === 'saved' && !dirty && <span className="text-sm text-success">Saved</span>}
      </div>
    </div>
  )
}

/** Pick a member to hand ownership to, then confirm. */
function TransferOwnership({ team, members }: { team: Team; members: TeamMember[] }) {
  const [open, setOpen] = useState(false)
  const [target, setTarget] = useState<TeamMember | null>(null)
  const candidates = members.filter((m) => m.role !== 'owner')

  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        className="flex items-center gap-3 px-4 py-3.5 text-left hover:bg-accent/40"
      >
        <span className="flex-1 text-[15px] font-semibold">Transfer ownership</span>
        <ChevronRight className="size-4 text-muted-foreground" />
      </button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Transfer ownership</DialogTitle>
            <DialogDescription>
              Pick who becomes the owner of {team.name}. You'll stay on as an admin.
            </DialogDescription>
          </DialogHeader>
          {candidates.length === 0 ? (
            <p className="text-sm text-muted-foreground">
              There's no one else on the team yet. Invite someone first.
            </p>
          ) : (
            <div className="flex max-h-80 flex-col divide-y overflow-y-auto rounded-xl border">
              {candidates.map((m) => (
                <button
                  key={m.member.id}
                  type="button"
                  onClick={() => {
                    setOpen(false)
                    setTarget(m)
                  }}
                  className="flex items-center gap-3 px-3 py-2.5 text-left hover:bg-accent/40"
                >
                  <Avatar name={memberName(m.member)} imageUrl={memberAvatarUrl(m.member)} size="lg" />
                  <span className="flex-1 truncate text-sm font-semibold">{memberName(m.member)}</span>
                  <span className="text-xs text-muted-foreground capitalize">{m.role}</span>
                </button>
              ))}
            </div>
          )}
        </DialogContent>
      </Dialog>
      {target && (
        <PromoteToOwnerDialog
          teamId={team.id}
          memberId={target.member.id}
          memberName={memberName(target.member)}
          open={!!target}
          onOpenChange={(o) => !o && setTarget(null)}
        />
      )}
    </>
  )
}
