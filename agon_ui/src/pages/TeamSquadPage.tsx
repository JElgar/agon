import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from 'react-router-dom'
import {
  ChevronRight,
  Crown,
  LogOut,
  MoreHorizontal,
  Search,
  ShieldMinus,
  ShieldPlus,
  UserMinus,
  UserPlus,
  X,
} from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { Avatar } from '@/components/agon/Avatar'
import { InviteToTeamDialog } from '@/components/agon/InviteToTeamDialog'
import { LeaveTeamDialog } from '@/components/agon/LeaveTeamDialog'
import { PromoteToOwnerDialog } from '@/components/agon/PromoteToOwnerDialog'
import { SubpageHeader } from '@/components/agon/team/TeamUi'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { useTeamContext } from '@/hooks/useTeamContext'
import { memberAvatarUrl, memberName } from '@/lib/members'
import { cn } from '@/lib/utils'

type TeamMember = components['schemas']['TeamMember']

const GROUPS = [
  { title: 'OWNER', test: (m: TeamMember) => !isPending(m) && m.role === 'owner' },
  { title: 'ADMINS', test: (m: TeamMember) => !isPending(m) && m.role === 'admin' },
  { title: 'MEMBERS', test: (m: TeamMember) => !isPending(m) && m.role === 'member' },
  { title: 'INVITED', test: (m: TeamMember) => isPending(m) },
]

function isPending(m: TeamMember): boolean {
  return m.member.invitation?.status === 'pending'
}

/**
 * A team's squad: everyone on the team, searchable, grouped Owner /
 * Admins / Members, opened from the members count on the team page or
 * from Settings.
 *
 * Owners and admins (9, admin view) also see the Invited group, "+ Invite
 * people", and a ⋯ menu on each row: promote or demote, promote to owner
 * (owner only), remove, or cancel a pending invite. Everyone else (9b,
 * member view) gets a read-only list whose rows open the player's profile,
 * and "Leave team" (the owner has to transfer ownership first, which
 * `LeaveTeamDialog` handles).
 */
export function TeamSquadPage() {
  const { teamId } = useParams()
  const navigate = useNavigate()
  const ctx = useTeamContext(teamId)
  const [q, setQ] = useState('')
  const team = ctx.team
  const needle = q.trim().toLowerCase()

  const groups = GROUPS.filter((g) => g.title !== 'INVITED' || ctx.canManage)
    .map((g) => ({
      title: g.title,
      rows: ctx.members.filter(
        (m) => g.test(m) && (!needle || memberName(m.member).toLowerCase().includes(needle)),
      ),
    }))
    .filter((g) => g.rows.length > 0)

  const existingUserIds = ctx.members
    .map((m) => (m.member.type === 'User' ? m.member.user_id : null))
    .filter((id): id is string => id !== null)
  const count = ctx.activeMembers.length

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-4">
      <SubpageHeader
        backTo={`/teams/${teamId}`}
        leading={
          team && (
            <Avatar
              name={team.name}
              imageUrl={team.logo?.image_url}
              size="lg"
              className="size-11 rounded-[14px] text-sm"
              imagePx={44}
            />
          )
        }
        title="Squad"
        subtitle={team ? `${team.name} · ${count} ${count === 1 ? 'member' : 'members'}` : undefined}
      />

      {ctx.canManage && team && (
        <InviteToTeamDialog teamId={team.id} excludeUserIds={existingUserIds}>
          <Button className="h-11 gap-2 rounded-2xl">
            <UserPlus className="size-4" />
            Invite people
          </Button>
        </InviteToTeamDialog>
      )}

      <div
        className={cn(
          'flex h-11 items-center gap-2 rounded-[14px] border bg-card px-3.5',
          q && 'border-primary ring-3 ring-banner-tint',
        )}
      >
        <Search className="size-4 text-muted-foreground" />
        <input
          aria-label="Search squad"
          placeholder="Search squad…"
          value={q}
          onChange={(e) => setQ(e.target.value)}
          className="min-w-0 flex-1 bg-transparent text-[15px] outline-none placeholder:text-muted-foreground"
        />
        {q && (
          <button type="button" aria-label="Clear search" onClick={() => setQ('')}>
            <X className="size-4 text-muted-foreground" />
          </button>
        )}
      </div>

      {ctx.membersQuery.isLoading ? (
        <div className="h-48 animate-pulse rounded-[20px] bg-card" aria-hidden />
      ) : groups.length === 0 ? (
        <div className="rounded-[20px] border bg-card px-4 py-6 text-center text-sm text-muted-foreground">
          {needle ? `No one in the squad matches “${q.trim()}”.` : 'No members yet.'}
        </div>
      ) : (
        groups.map((g) => (
          <section key={g.title} className="flex flex-col gap-2">
            <h2 className="px-1 text-[11px] font-bold tracking-wider text-muted-foreground">
              {needle ? `${g.title} · ${g.rows.length}` : g.title}
            </h2>
            <div className="flex flex-col divide-y overflow-hidden rounded-[20px] border bg-card">
              {g.rows.map((m) => (
                <SquadRow
                  key={m.member.id}
                  member={m}
                  teamId={teamId!}
                  currentUserId={ctx.currentUserId}
                  canManage={ctx.canManage}
                  viewerIsOwner={ctx.isOwner}
                />
              ))}
            </div>
          </section>
        ))
      )}

      {ctx.membersQuery.hasNextPage && (
        <Button
          variant="outline"
          shape="pill"
          disabled={ctx.membersQuery.isFetchingNextPage}
          onClick={() => ctx.membersQuery.fetchNextPage()}
        >
          {ctx.membersQuery.isFetchingNextPage ? 'Loading…' : 'Load more members'}
        </Button>
      )}

      {/* Admins leave from the same place; the owner is walked through
          transferring ownership first. */}
      {ctx.myRole && team && (
        <LeaveTeamDialog
          teamId={team.id}
          teamName={team.name}
          myRole={ctx.myRole}
          members={ctx.members}
          currentUserId={ctx.currentUserId}
          onLeft={() => navigate('/teams')}
        >
          <Button
            variant="outline"
            className="mt-2 h-11 gap-2 rounded-2xl border-destructive/30 bg-card text-destructive hover:bg-destructive/10 hover:text-destructive"
          >
            <LogOut className="size-4" />
            Leave team
          </Button>
        </LeaveTeamDialog>
      )}
    </div>
  )
}

/**
 * One squad row: avatar (gold ring for the owner), name, a role tag, and —
 * for owners and admins, on anyone but the owner and themselves — a ⋯ menu
 * of actions. Without the menu the row opens the player's profile.
 */
function SquadRow({
  member,
  teamId,
  currentUserId,
  canManage,
  viewerIsOwner,
}: {
  member: TeamMember
  teamId: string
  currentUserId?: string
  canManage: boolean
  viewerIsOwner: boolean
}) {
  const queryClient = useQueryClient()
  const [promoteToOwnerOpen, setPromoteToOwnerOpen] = useState(false)
  const isYou = member.member.type === 'User' && member.member.user_id === currentUserId
  const pending = isPending(member)
  const name = memberName(member.member)
  const userId = member.member.type === 'User' ? member.member.user_id : null
  const menu = canManage && member.role !== 'owner' && !isYou

  const invalidate = () => queryClient.invalidateQueries({ queryKey: ['team-members', teamId] })
  const roleMutation = useMutation({
    mutationFn: async (role: 'admin' | 'member') => {
      const { error } = await fetchClient.PATCH('/teams/{team_id}/members/{member_id}', {
        params: { path: { team_id: teamId, member_id: member.member.id } },
        body: { role },
      })
      if (error) throw new Error('Failed to update role')
    },
    onSuccess: invalidate,
  })
  const removeMutation = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.DELETE('/teams/{team_id}/members/{member_id}', {
        params: { path: { team_id: teamId, member_id: member.member.id } },
      })
      if (error) throw new Error('Failed to remove member')
    },
    onSuccess: invalidate,
  })
  const busy = roleMutation.isPending || removeMutation.isPending
  // Ownership only goes to someone who has accepted.
  const canPromoteToOwner = viewerIsOwner && !pending

  const tag = pending
    ? { label: 'Invited', cls: 'bg-muted text-muted-foreground' }
    : member.role === 'owner'
      ? { label: 'Owner', cls: 'bg-warning/25 text-foreground' }
      : member.role === 'admin'
        ? { label: 'Admin', cls: 'bg-accent text-accent-foreground' }
        : null

  const body = (
    <>
      <Avatar
        name={name}
        imageUrl={memberAvatarUrl(member.member)}
        size="lg"
        className={cn(
          'size-10',
          member.role === 'owner' && !pending && 'ring-2 ring-warning ring-offset-2 ring-offset-card',
        )}
      />
      <span className={cn('min-w-0 flex-1', pending && 'opacity-60')}>
        <span className="block truncate text-[15px] font-semibold">
          {name}
          {isYou && <span className="text-muted-foreground"> (you)</span>}
        </span>
      </span>
      {tag && (
        <span className={cn('shrink-0 rounded-full px-2 py-0.5 text-[11px] font-bold', tag.cls)}>
          {tag.label}
        </span>
      )}
    </>
  )

  if (!menu) {
    return userId ? (
      <Link
        to={`/users/${userId}`}
        className={cn('flex items-center gap-3 px-4 py-3 hover:bg-accent/40', isYou && 'bg-banner-tint')}
      >
        {body}
        <ChevronRight className="size-4 shrink-0 text-muted-foreground/60" />
      </Link>
    ) : (
      <div className="flex items-center gap-3 px-4 py-3">{body}</div>
    )
  }

  return (
    <div className="flex items-center gap-3 px-4 py-3">
      {body}
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            variant="ghost"
            size="icon"
            className="size-9 shrink-0 rounded-full"
            disabled={busy}
            aria-label={`Actions for ${name}`}
          >
            <MoreHorizontal className="size-4" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          {pending ? (
            <DropdownMenuItem
              className="text-destructive focus:bg-destructive/10 focus:text-destructive"
              disabled={busy}
              onSelect={() => removeMutation.mutate()}
            >
              <X />
              Cancel invite
            </DropdownMenuItem>
          ) : (
            <>
              {member.role === 'admin' ? (
                <DropdownMenuItem disabled={busy} onSelect={() => roleMutation.mutate('member')}>
                  <ShieldMinus />
                  Demote to member
                </DropdownMenuItem>
              ) : (
                <DropdownMenuItem disabled={busy} onSelect={() => roleMutation.mutate('admin')}>
                  <ShieldPlus />
                  Promote to admin
                </DropdownMenuItem>
              )}
              {canPromoteToOwner && (
                <DropdownMenuItem disabled={busy} onSelect={() => setPromoteToOwnerOpen(true)}>
                  <Crown />
                  Promote to owner
                </DropdownMenuItem>
              )}
              <DropdownMenuSeparator />
              <DropdownMenuItem
                className="text-destructive focus:bg-destructive/10 focus:text-destructive"
                disabled={busy}
                onSelect={() => removeMutation.mutate()}
              >
                <UserMinus />
                Remove from team
              </DropdownMenuItem>
            </>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
      {canPromoteToOwner && (
        <PromoteToOwnerDialog
          teamId={teamId}
          memberId={member.member.id}
          memberName={name}
          open={promoteToOwnerOpen}
          onOpenChange={setPromoteToOwnerOpen}
        />
      )}
    </div>
  )
}
