import { useEffect, useRef, useState } from 'react'
import { showsPlayerPictures, SidePlayers } from '@/components/agon/SidePlayers'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Check, ChevronLeft, ChevronRight, Copy, Link2, Share } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { Switch } from '@/components/ui/switch'
import { Sheet, SheetContent, SheetDescription, SheetTitle } from '@/components/ui/sheet'
import { isHeadToHead, joinLink, sideDisplayName, shareLink, tournamentJoinLink } from '@/lib/members'
import { resolveSideColour } from '@/lib/sideColours'
import { cn } from '@/lib/utils'

type Match = components['schemas']['Match']
type Tournament = components['schemas']['Tournament']
type JoinLink = components['schemas']['JoinLink']
type JoinLinkScope = components['schemas']['JoinLinkScope']

type Mode = 'off' | 'any' | 'specific'

const MODE_LABELS: Record<Mode, string> = {
  off: 'Off',
  any: 'Any team',
  specific: 'Specific teams',
}

/** A link row in "Manage links": what it allows and how to open it. */
interface ManagedLink {
  id: string
  url: string
  summary: string
}

/** What the sheet needs from a match or a tournament. */
interface ShareTarget {
  title: string
  subtitle: string
  /** The plain page link, shared when joining is off. */
  plainUrl: string
  modes: Mode[]
  /** What the "any" choice is called ("Any team" for a match, "Anyone" for a tournament). */
  anyLabel: string
  /** The link for the chosen settings, once there is one (null while off or incomplete). */
  linkUrl: string | null
  /** Whether `linkUrl` was made earlier rather than just now. */
  linkReused: boolean
  linkLoading: boolean
  linkError: boolean
  mode: Mode
  setMode: (mode: Mode) => void
  helper: Record<Mode, string>
  /** The settings under the mode switch (team picker, unassigned toggle). */
  options: React.ReactNode
  managed: ManagedLink[]
  managedLoading: boolean
  revoke: (id: string) => void
  revoking: boolean
}

async function copyText(url: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(url)
    return true
  } catch {
    window.prompt('Copy this link:', url)
    return false
  }
}

function ShareSheetBody({ target, shareTitle }: { target: ShareTarget; shareTitle: string }) {
  const [managing, setManaging] = useState(false)
  const [copied, setCopied] = useState(false)

  useEffect(() => {
    if (!copied) return
    const id = setTimeout(() => setCopied(false), 2000)
    return () => clearTimeout(id)
  }, [copied])

  if (managing) {
    return (
      <div className="flex flex-col gap-4">
        <button
          type="button"
          onClick={() => setManaging(false)}
          className="flex items-center gap-1 self-start text-sm font-bold text-primary"
        >
          <ChevronLeft className="size-4" /> Share
        </button>
        <div>
          <SheetTitle className="font-display text-[22px] font-extrabold">Join links</SheetTitle>
          <SheetDescription>
            Sharing reuses the link that matches your settings. Revoke one and it stops working
            for everyone who has it.
          </SheetDescription>
        </div>
        {target.managedLoading ? (
          <p className="text-sm text-muted-foreground">Loading…</p>
        ) : target.managed.length === 0 ? (
          <p className="text-sm text-muted-foreground">No active join links.</p>
        ) : (
          <ul className="flex flex-col divide-y rounded-2xl border border-edge px-3.5">
            {target.managed.map((link) => (
              <li key={link.id} className="flex items-center gap-2.5 py-3">
                <span className="min-w-0 flex-1 text-[15px] font-bold">{link.summary}</span>
                <button
                  type="button"
                  aria-label="Copy link"
                  onClick={() => copyText(link.url)}
                  className="flex size-[34px] items-center justify-center rounded-full border border-edge hover:bg-muted"
                >
                  <Copy className="size-4" />
                </button>
                <button
                  type="button"
                  disabled={target.revoking}
                  onClick={() => target.revoke(link.id)}
                  className="px-0.5 text-[13px] font-bold text-destructive disabled:opacity-50"
                >
                  Revoke
                </button>
              </li>
            ))}
          </ul>
        )}
        <p className="text-xs leading-snug text-muted-foreground">
          Revoked links show "This link is no longer active" to anyone who opens them. People who
          already joined stay.
        </p>
      </div>
    )
  }

  const off = target.mode === 'off'
  const url = off ? target.plainUrl : target.linkUrl
  const status = off
    ? 'Plain page link · joining is switched off'
    : target.linkError
      ? 'Could not get a join link. Try again.'
      : target.linkLoading || !target.linkUrl
        ? 'Getting your link…'
        : target.linkReused
          ? 'Reusing the link you already have for these settings'
          : 'New link created · it is reused next time'

  return (
    <div className="flex flex-col gap-4">
      <div>
        <SheetTitle className="font-display text-[22px] font-extrabold">{target.title}</SheetTitle>
        <SheetDescription>{target.subtitle}</SheetDescription>
      </div>

      <div className="flex flex-col gap-2.5">
        <span className="text-[13px] font-semibold text-muted-foreground">
          Anyone you share the link with can join…
        </span>
        <div role="radiogroup" className="flex gap-1 rounded-2xl bg-muted p-1">
          {target.modes.map((m) => (
            <button
              key={m}
              type="button"
              role="radio"
              aria-checked={target.mode === m}
              onClick={() => target.setMode(m)}
              className={cn(
                'flex-1 rounded-xl py-2.5 text-sm font-bold',
                target.mode === m ? 'bg-primary text-primary-foreground' : 'text-muted-foreground',
              )}
            >
              {m === 'any' ? target.anyLabel : MODE_LABELS[m]}
            </button>
          ))}
        </div>
        <span className="text-[13px] leading-snug text-muted-foreground">
          {target.helper[target.mode]}
        </span>
      </div>

      {target.options}

      <div className="flex flex-col gap-2">
        <div className="flex items-center gap-2.5 rounded-2xl border border-edge bg-muted px-3.5 py-3">
          <Link2 className="size-[18px] shrink-0 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate text-sm font-medium">
            {url ?? 'Pick at least one team'}
          </span>
        </div>
        <span
          className={cn(
            'text-xs font-semibold',
            target.linkError ? 'text-destructive' : 'text-muted-foreground',
          )}
        >
          {status}
        </span>
      </div>

      <div className="flex gap-2.5">
        <button
          type="button"
          disabled={!url}
          onClick={async () => url && setCopied(await copyText(url))}
          className="flex h-[54px] flex-1 items-center justify-center gap-2 rounded-2xl bg-primary text-base font-bold text-primary-foreground disabled:opacity-50"
        >
          {copied ? <Check className="size-4" /> : <Copy className="size-4" />}
          {copied ? 'Copied!' : 'Copy link'}
        </button>
        <button
          type="button"
          disabled={!url}
          onClick={() => url && shareLink(url, shareTitle)}
          className="flex h-[54px] flex-1 items-center justify-center gap-2 rounded-2xl border border-edge bg-card text-base font-bold disabled:opacity-50"
        >
          <Share className="size-[18px]" /> Share…
        </button>
      </div>

      <button
        type="button"
        onClick={() => setManaging(true)}
        className="flex items-center justify-between py-0.5 text-sm font-bold text-primary"
      >
        <span>Manage links ({target.managed.length})</span>
        <ChevronRight className="size-4" />
      </button>
    </div>
  )
}

function SheetShell({
  open,
  onOpenChange,
  children,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  children: React.ReactNode
}) {
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side="bottom"
        className="mx-auto max-h-[92dvh] max-w-md overflow-y-auto rounded-t-[28px] px-5 pt-6 pb-8"
      >
        {children}
      </SheetContent>
    </Sheet>
  )
}

function scopeSummary(scope: JoinLinkScope | undefined, match: Match): string {
  // A match link with no scope lets people join any side, or no side.
  if (!scope) return 'Any team, or no team'
  const ids = scope.side_ids
  // The server sends `null`, not an absent key, for "any side".
  if (ids == null) return scope.allow_unassigned ? 'Any team, or no team' : 'Any team'
  if (ids.length === 0) return 'No team (unassigned)'
  const names = ids.map((id, i) => sideDisplayName(match.sides.find((s) => s.id === id)) ?? `Side ${i + 1}`)
  const label = names.length === 1 ? `${names[0]} only` : `${names.join(' or ')}`
  return scope.allow_unassigned ? `${label}, or no team` : label
}

type MatchSide = components['schemas']['MatchSide']

function SideChoice({
  name,
  colour,
  side,
  detail,
  checked,
  onToggle,
}: {
  name: string
  colour?: string
  side: MatchSide
  detail: string
  checked: boolean
  onToggle: () => void
}) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={checked}
      onClick={onToggle}
      className={cn(
        'flex items-center gap-3 rounded-2xl p-3 text-left',
        checked ? 'border-2 border-primary bg-primary/10' : 'border border-edge bg-card',
      )}
    >
      {showsPlayerPictures(side) ? (
        <SidePlayers side={side} size={28} />
      ) : (
        <span
          className="size-[22px] shrink-0 rounded-[7px] border border-edge"
          style={{ background: colour ?? 'transparent' }}
        />
      )}
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="text-[15px] font-bold">{name}</span>
        <span className="text-[13px] text-muted-foreground">{detail}</span>
      </span>
      <span
        className={cn(
          'flex size-[22px] shrink-0 items-center justify-center rounded-[7px]',
          checked ? 'bg-primary text-primary-foreground' : 'border-2 border-muted-foreground/60',
        )}
      >
        {checked && <Check className="size-3.5" strokeWidth={3.4} />}
      </span>
    </button>
  )
}

/**
 * The share sheet for a match's admins: choose who can join with the link
 * (nobody, any side, or specific sides), then copy or share it. A link with
 * the chosen settings is reused if one exists, else made — the API's
 * `POST /matches/{id}/join-links` does that, so sharing twice with the same
 * settings gives the same link.
 */
export function ShareMatchSheet({
  match,
  open,
  onOpenChange,
}: {
  match: Match
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const queryClient = useQueryClient()
  const [mode, setMode] = useState<Mode>('any')
  const [sideIds, setSideIds] = useState<string[]>([])
  const [allowUnassigned, setAllowUnassigned] = useState(true)
  const openedAt = useRef(0)
  useEffect(() => {
    if (open) openedAt.current = Date.now()
  }, [open])

  const hasTeams = match.sides.length > 1 && !isHeadToHead(match)
  const modes: Mode[] = hasTeams ? ['off', 'any', 'specific'] : ['off', 'any']

  const scope: JoinLinkScope | null =
    mode === 'off' || (mode === 'specific' && sideIds.length === 0)
      ? null
      : {
          side_ids: mode === 'any' ? undefined : sideIds,
          allow_unassigned: match.allow_unassigned && allowUnassigned,
        }

  const linkKey = ['match-join-links', match.id]
  const link = useQuery({
    queryKey: ['match-share-link', match.id, scope],
    enabled: open && scope != null,
    staleTime: Infinity,
    retry: false,
    queryFn: async (): Promise<JoinLink> => {
      const { data, error } = await fetchClient.POST('/matches/{match_id}/join-links', {
        params: { path: { match_id: match.id } },
        body: { scope: scope! },
      })
      if (error || !data) throw new Error('Could not get a join link')
      queryClient.invalidateQueries({ queryKey: linkKey })
      return data
    },
  })

  const links = useQuery({
    queryKey: linkKey,
    enabled: open,
    queryFn: async (): Promise<JoinLink[]> => {
      const { data, error } = await fetchClient.GET('/matches/{match_id}/join-links', {
        params: { path: { match_id: match.id } },
      })
      if (error || !data) throw new Error('Failed to load join links')
      return data
    },
  })

  const revoke = useMutation({
    mutationFn: async (joinLinkId: string) => {
      const { error } = await fetchClient.DELETE('/matches/{match_id}/join-links/{join_link_id}', {
        params: { path: { match_id: match.id, join_link_id: joinLinkId } },
      })
      if (error) throw new Error('Could not revoke join link')
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: linkKey })
      queryClient.removeQueries({ queryKey: ['match-share-link', match.id] })
    },
  })

  const toggleSide = (id: string) =>
    setSideIds((prev) => (prev.includes(id) ? prev.filter((s) => s !== id) : [...prev, id]))

  const options = (
    <>
      {mode === 'specific' && (
        <div className="flex flex-col gap-2">
          {match.sides.map((side, i) => (
            <SideChoice
              key={side.id}
              name={sideDisplayName(side) ?? `Side ${i + 1}`}
              colour={resolveSideColour(side)}
              side={side}
              detail={
                side.max_players != null
                  ? `${side.player_count} of ${side.max_players} spots filled`
                  : `${side.player_count} joined`
              }
              checked={sideIds.includes(side.id)}
              onToggle={() => toggleSide(side.id)}
            />
          ))}
        </div>
      )}
      {mode !== 'off' && match.allow_unassigned && !isHeadToHead(match) && (
        <label className="flex items-center gap-2.5 rounded-2xl border border-edge p-4">
          <span className="flex flex-1 flex-col gap-0.5">
            <span className="text-[15px] font-semibold">Also let people join without a team</span>
            <span className="text-[13px] text-muted-foreground">
              They show up as unassigned and you place them later
            </span>
          </span>
          <Switch checked={allowUnassigned} onCheckedChange={setAllowUnassigned} />
        </label>
      )}
    </>
  )

  const created = link.data ? new Date(link.data.created_at).getTime() : 0
  const target: ShareTarget = {
    title: 'Share this match',
    subtitle: match.name,
    plainUrl: `${window.location.origin}/matches/${match.id}`,
    modes,
    anyLabel: hasTeams ? 'Any team' : 'Anyone',
    linkUrl: link.data ? joinLink(link.data.token) : null,
    linkReused: created < openedAt.current,
    linkLoading: link.isFetching,
    linkError: link.isError,
    mode,
    setMode,
    helper: {
      off: 'The link just opens the match page. Nobody can join with it, they still need an invite.',
      any: hasTeams
        ? 'Anyone with the link can pick a team and join, while there is room.'
        : 'Anyone with the link can join, while there is room.',
      specific: 'Only people joining a team you tick can join with the link.',
    },
    options,
    managed: (links.data ?? [])
      .filter((l) => !l.revoked_at)
      .map((l) => ({ id: l.id, url: joinLink(l.token), summary: scopeSummary(l.scope, match) })),
    managedLoading: links.isLoading,
    revoke: (id) => revoke.mutate(id),
    revoking: revoke.isPending,
  }

  return (
    <SheetShell open={open} onOpenChange={onOpenChange}>
      <ShareSheetBody target={target} shareTitle={match.name} />
    </SheetShell>
  )
}

/**
 * The share sheet for a teamless tournament's admins: joining off (plain page
 * link) or on (a join link, reused if one is already active).
 */
export function ShareTournamentSheet({
  tournament,
  open,
  onOpenChange,
}: {
  tournament: Tournament
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const queryClient = useQueryClient()
  const [mode, setMode] = useState<Mode>('any')
  const openedAt = useRef(0)
  useEffect(() => {
    if (open) openedAt.current = Date.now()
  }, [open])

  const linkKey = ['tournament', tournament.id, 'join-links']
  const link = useQuery({
    queryKey: ['tournament-share-link', tournament.id],
    enabled: open && mode === 'any',
    staleTime: Infinity,
    retry: false,
    queryFn: async (): Promise<JoinLink> => {
      const { data, error } = await fetchClient.POST('/tournaments/{tournament_id}/join-links', {
        params: { path: { tournament_id: tournament.id } },
      })
      if (error || !data) throw new Error('Could not get a join link')
      queryClient.invalidateQueries({ queryKey: linkKey })
      return data
    },
  })

  const links = useQuery({
    queryKey: linkKey,
    enabled: open,
    queryFn: async (): Promise<JoinLink[]> => {
      const { data, error } = await fetchClient.GET('/tournaments/{tournament_id}/join-links', {
        params: { path: { tournament_id: tournament.id } },
      })
      if (error || !data) throw new Error('Could not load join links')
      return data
    },
  })

  const revoke = useMutation({
    mutationFn: async (linkId: string) => {
      const { error } = await fetchClient.DELETE(
        '/tournaments/{tournament_id}/join-links/{join_link_id}',
        { params: { path: { tournament_id: tournament.id, join_link_id: linkId } } },
      )
      if (error) throw new Error('Could not revoke that link')
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: linkKey })
      queryClient.removeQueries({ queryKey: ['tournament-share-link', tournament.id] })
    },
  })

  const created = link.data ? new Date(link.data.created_at).getTime() : 0
  const active = (links.data ?? []).filter((l) => !l.revoked_at)
  const target: ShareTarget = {
    title: 'Share this tournament',
    subtitle: tournament.name,
    plainUrl: `${window.location.origin}/tournaments/${tournament.id}`,
    modes: ['off', 'any'],
    anyLabel: 'Anyone',
    linkUrl: link.data ? tournamentJoinLink(link.data.token) : null,
    linkReused: created < openedAt.current,
    linkLoading: link.isFetching,
    linkError: link.isError,
    mode,
    setMode,
    helper: {
      off: 'The link just opens the tournament page. Nobody can join with it, an admin has to add them.',
      any: 'Anyone with the link can join until the tournament starts.',
      specific: '',
    },
    options: null,
    managed: active.map((l, i) => ({
      id: l.id,
      url: tournamentJoinLink(l.token),
      summary: `Link ${active.length - i}`,
    })),
    managedLoading: links.isLoading,
    revoke: (id) => revoke.mutate(id),
    revoking: revoke.isPending,
  }

  return (
    <SheetShell open={open} onOpenChange={onOpenChange}>
      <ShareSheetBody target={target} shareTitle={tournament.name} />
    </SheetShell>
  )
}
