import { racketScoreFrom, scoredInSets } from '@/lib/racket'
import { headlineBySide, setsBySide, singleGamePoints } from '@/lib/score'
import type { components } from '@/types/api'
import { cn } from '@/lib/utils'
import { PlayerRow, SideHeading, SideSwatch, cardClass, SidesGrid, type PlayersLayout } from '@/components/agon/football/FootballMatchView'
import { useViewerFollowing } from '@/hooks/useViewerFollowing'
import { sideDisplayName } from '@/lib/members'

type Match = components['schemas']['Match']
type MatchPlayer = components['schemas']['MatchPlayer']
type Score = components['schemas']['Score']

function sideLabel(match: Match, idx: number): string {
  return sideDisplayName(match.sides[idx]) ?? (idx === 0 ? 'Side A' : 'Side B')
}

/** "Set by set" or "Game by game": each side's games per set or points per
 *  game, the winner of each in bold. Nothing for a match of one game, whose
 *  points are already its score. */
export function SetsCard({ match, score }: { match: Match; score: Score }) {
  const sets = setsBySide(score)
  if (!sets || singleGamePoints(match, score)) return null
  const racket = racketScoreFrom(score)
  const unit = racket && !scoredInSets(racket) ? 'Game' : 'Set'
  const [a, b] = match.sides
  const sa = sets[a?.id ?? ''] ?? []
  const sb = sets[b?.id ?? ''] ?? []
  const count = Math.max(sa.length, sb.length)
  if (count === 0) return null
  // Not counted off the columns: a live match's last one is still being played.
  const won = headlineBySide(score)
  const setsA = won[a?.id ?? ''] ?? 0
  const setsB = won[b?.id ?? ''] ?? 0
  // Past five the columns scroll rather than squeeze the names out.
  const grid = {
    gridTemplateColumns: `minmax(0,1fr) repeat(${count}, 34px) 40px`,
    minWidth: count > 5 ? 140 + count * 38 : undefined,
  }

  const row = (idx: number, mine: number[], theirs: number[], sets: number, otherSets: number) => (
    <div style={grid} className="grid min-h-11 items-center gap-x-1 border-t border-hairline text-sm tabular-nums">
      <span className="flex min-w-0 items-center gap-2 font-semibold">
        <SideSwatch side={match.sides[idx]} index={idx} size={10} />
        <span className="truncate">{sideLabel(match, idx)}</span>
      </span>
      {Array.from({ length: count }, (_, i) => {
        const g = mine[i] ?? 0
        const setWon = g > (theirs[i] ?? 0)
        return (
          <span key={i} className={cn('text-center text-base', setWon ? 'font-extrabold text-foreground' : 'text-muted-foreground')}>
            {g}
          </span>
        )
      })}
      <span className={cn('text-right font-display text-lg font-extrabold', sets < otherSets && 'text-ink-faint')}>{sets}</span>
    </div>
  )

  return (
    <section className={cn(cardClass, 'flex flex-col pb-2')}>
      <span className="pb-2.5 text-[15px] font-bold">{`${unit} by ${unit.toLowerCase()}`}</span>
      <div className="overflow-x-auto">
        <div style={grid} className="grid items-center gap-x-1 pb-2 text-[11px] font-bold tracking-[0.4px] text-muted-foreground">
          <span />
          {Array.from({ length: count }, (_, i) => (
            <span key={i} className="text-center">
              {`${unit[0]}${i + 1}`}
            </span>
          ))}
          <span className="text-right">{unit}s</span>
        </div>
        {row(0, sa, sb, setsA, setsB)}
        {row(1, sb, sa, setsB, setsA)}
      </div>
    </section>
  )
}

/** The Players tab for sports without per-player stats: each side's roster
 *  with Follow buttons, and the result beside each side's name. */
export function RosterTab({
  match,
  currentUserId,
  result,
  footer,
  layout = 'stack',
  canManage,
}: {
  match: Match
  currentUserId?: string
  /** "Won" / "Lost" / "Drew" per side id, once there's a result. */
  result?: Record<string, string>
  footer?: React.ReactNode
  /** `columns` puts the sides side by side on the desktop board. */
  layout?: PlayersLayout
  /** Viewer is an owner/admin — shows the make/remove-admin menu on each row of a live match. */
  canManage?: boolean
}) {
  const following = useViewerFollowing(currentUserId)
  const unassigned = match.players.filter((p) => !match.sides.some((s) => s.id === p.side_id))
  const row = (p: MatchPlayer, i: number) => (
    <PlayerRow
      key={p.member.id}
      player={p}
      first={i === 0}
      currentUserId={currentUserId}
      followingIds={result && Object.keys(result).length > 0 ? undefined : following.data}
      matchId={match.id}
      canManage={canManage && !(result && Object.keys(result).length > 0)}
    />
  )
  const count = (n: number) => `${n} ${n === 1 ? 'player' : 'players'}`
  return (
    <>
      <SidesGrid columns={layout === 'columns'}>
        {match.sides.map((side, idx) => {
          const players = match.players.filter((p) => p.side_id === side.id)
          const res = result?.[side.id]
          return (
            <div key={side.id} className="flex flex-col gap-3.5">
              <SideHeading side={side} index={idx} name={sideLabel(match, idx)} meta={`${res ? `${res} · ` : ''}${count(players.length)}`} />
              <section className="flex flex-col overflow-hidden rounded-[20px] border bg-card">
                {players.length === 0 && <p className="px-4 py-5 text-sm text-muted-foreground">No players yet.</p>}
                {players.map(row)}
              </section>
            </div>
          )
        })}
      </SidesGrid>
      {unassigned.length > 0 && (
        <div className="flex flex-col gap-3.5">
          <div className="mt-1.5 flex items-center gap-2.5 px-1">
            <span className="flex-1 font-display text-[19px] font-bold">Not on a side yet</span>
            <span className="text-[13px] text-muted-foreground">{count(unassigned.length)}</span>
          </div>
          <section className="flex flex-col overflow-hidden rounded-[20px] border bg-card">{unassigned.map(row)}</section>
        </div>
      )}
      {footer}
    </>
  )
}
