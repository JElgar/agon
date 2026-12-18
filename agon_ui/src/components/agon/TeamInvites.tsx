import { Link } from 'react-router-dom'
import { formatDistanceToNow } from 'date-fns'
import { ChevronRight, Mail, X } from 'lucide-react'
import type { components } from '@/types/api'
import { teamInviteTargetHref, teamInviteTargetLabel, useTeamInvites } from '@/lib/teamInvites'
import { Avatar } from '@/components/agon/Avatar'
import { Button } from '@/components/ui/button'

type TeamInvite = components['schemas']['TeamInvite']

/** Shown to a team's owner/admins on the team page while invites are
 *  waiting on an answer. */
export function TeamInvitesBanner({ teamId }: { teamId: string }) {
  const invites = useTeamInvites(teamId)
  const pending = (invites.data ?? []).filter((i) => i.status === 'pending')
  if (pending.length === 0) return null
  return (
    <Link
      to={`/teams/${teamId}/invites`}
      className="flex items-center gap-3 rounded-2xl border border-primary/30 bg-primary/5 p-3.5 transition-colors hover:bg-primary/10"
    >
      <span className="grid size-9 shrink-0 place-items-center rounded-full bg-primary text-primary-foreground">
        <Mail className="size-4" />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block text-[15px] font-semibold">
          {pending.length === 1 ? '1 invite' : `${pending.length} invites`} waiting
        </span>
        <span className="block truncate text-sm text-muted-foreground">
          {pending.length === 1
            ? `Asked to ${teamInviteTargetLabel(pending[0])}`
            : 'From matches and tournaments'}
        </span>
      </span>
      <ChevronRight className="size-5 text-muted-foreground" />
    </Link>
  )
}

/** One row of a team's invites inbox: what it's to, who sent it, and
 *  Accept/Decline while it's pending. */
export function TeamInviteInboxRow({
  invite,
  onAnswer,
  busy,
}: {
  invite: TeamInvite
  onAnswer: (accept: boolean) => void
  busy: boolean
}) {
  const pending = invite.status === 'pending'
  return (
    <div className="flex items-start gap-3 py-1">
      <Avatar
        name={invite.target.type === 'MatchSide' ? invite.target.match_name : invite.target.tournament_name}
        size="md"
      />
      <div className="min-w-0 flex-1">
        <Link to={teamInviteTargetHref(invite)} className="block text-[15px] leading-snug">
          Asked to {invite.target.type === 'MatchSide' ? 'play in ' : 'enter '}
          <strong className="font-semibold">
            {invite.target.type === 'MatchSide'
              ? invite.target.match_name
              : invite.target.tournament_name}
          </strong>
        </Link>
        <p className="text-[13px] text-muted-foreground">
          {invite.target.type === 'MatchSide' ? 'Match' : 'Tournament'} ·{' '}
          {formatDistanceToNow(new Date(invite.invited_at), { addSuffix: true })}
          {!pending && <> · {invite.status}</>}
        </p>
        {pending && (
          <div className="mt-2 flex gap-2">
            <Button size="sm" shape="pill" disabled={busy} onClick={() => onAnswer(true)}>
              Accept
            </Button>
            <Button
              size="sm"
              shape="pill"
              variant="outline"
              disabled={busy}
              onClick={() => onAnswer(false)}
            >
              Decline
            </Button>
          </div>
        )}
      </div>
    </div>
  )
}

/** A pending invite to a team, as the match or tournament that sent it sees
 *  it, with a button to withdraw it. */
export function PendingTeamInviteRow({
  invite,
  logoUrl,
  onCancel,
  busy,
}: {
  invite: TeamInvite
  logoUrl?: string
  onCancel?: () => void
  busy?: boolean
}) {
  return (
    <div className="flex items-center gap-3">
      <Avatar name={invite.team_name} imageUrl={logoUrl} size="md" />
      <div className="min-w-0 flex-1">
        <p className="truncate text-[15px] font-semibold">{invite.team_name}</p>
        <p className="text-[13px] text-muted-foreground">
          Invited {formatDistanceToNow(new Date(invite.invited_at), { addSuffix: true })} ·
          waiting to accept
        </p>
      </div>
      {onCancel && (
        <Button
          size="icon"
          variant="ghost"
          className="size-8"
          aria-label={`Cancel the invite to ${invite.team_name}`}
          disabled={busy}
          onClick={onCancel}
        >
          <X className="size-4" />
        </Button>
      )}
    </div>
  )
}
