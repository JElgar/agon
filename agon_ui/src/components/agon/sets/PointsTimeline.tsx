import { useState } from 'react'
import { ChevronDown, ChevronUp } from 'lucide-react'
import { SideSwatch } from '@/components/agon/football/FootballMatchView'
import { singlesPlayers } from '@/components/agon/sets/singles'
import { sideDisplayName } from '@/lib/members'
import { playerNameFor } from '@/lib/liveScore'
import type { TimelineGame, TimelinePoint } from '@/lib/pointsTimeline'
import { cn } from '@/lib/utils'
import type { components } from '@/types/api'

type Match = components['schemas']['Match']

const POINT_KIND = {
  ace: 'Ace',
  double_fault: 'Double fault',
  winner: 'Winner',
  unforced_error: 'Unforced error',
}
const PAGE = 12

function clock(iso: string): string {
  return new Date(iso).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' })
}

function sideLabel(match: Match, sideId: string | undefined): string {
  const index = match.sides.findIndex((s) => s.id === sideId)
  return sideDisplayName(match.sides[index]) ?? (index === 1 ? 'Side B' : 'Side A')
}

/** Every point, newest first, grouped by game, and by set for tennis. Only
 *  the latest game starts open. */
export function PointsTimeline({
  match,
  games,
  failed,
  live,
}: {
  match: Match
  /** Undefined while they load. */
  games: TimelineGame[] | undefined
  failed: boolean
  live: boolean
}) {
  const [toggled, setToggled] = useState<Set<string>>(new Set())
  const [limit, setLimit] = useState(PAGE)

  if (!games || games.length === 0) {
    if (!games && !failed) return <div className="h-64 animate-pulse rounded-[20px] border bg-card" aria-hidden />
    return (
      <section className="rounded-[20px] border bg-card px-[18px] py-6 text-center text-sm text-muted-foreground">
        {failed
          ? "Couldn't load the points."
          : live
            ? 'Points will show up here as they are scored.'
            : 'This match was not scored point by point.'}
      </section>
    )
  }

  const latest = games[games.length - 1]
  const newestFirst = [...games].reverse()
  const shown = newestFirst.slice(0, limit)
  const toggle = (key: string) =>
    setToggled((prev) => {
      const next = new Set(prev)
      if (!next.delete(key)) next.add(key)
      return next
    })

  return (
    <>
      <section aria-label="Point by point" className="flex flex-col rounded-[20px] border bg-card px-1.5 py-1">
        {shown.map((game, i) => {
          const open = (game === latest) !== toggled.has(game.key)
          const newSet = game.set !== undefined && game.set !== shown[i - 1]?.set
          const status = game.winnerSideId
            ? `Won by ${sideLabel(match, game.winnerSideId)}`
            : live
              ? 'In progress'
              : 'Not finished'
          const Chevron = open ? ChevronUp : ChevronDown
          return (
            <div key={game.key} className={cn('flex flex-col', i > 0 && 'border-t border-hairline')}>
              {newSet && (
                <span className="px-3 pt-4 text-xs font-bold tracking-[0.5px] text-muted-foreground uppercase">
                  Set {game.set}
                </span>
              )}
              <button
                type="button"
                aria-expanded={open}
                onClick={() => toggle(game.key)}
                className="flex items-center gap-2.5 p-3 text-left"
              >
                <span className="flex min-w-0 flex-1 flex-col gap-px">
                  <span className="text-[15px] font-bold">{game.title}</span>
                  <span className="truncate text-[13px] text-muted-foreground">{status}</span>
                </span>
                <span className="font-display text-lg font-extrabold whitespace-nowrap tabular-nums">
                  {game.score[0]}–{game.score[1]}
                </span>
                <Chevron className="size-5 shrink-0 text-muted-foreground" />
              </button>
              {open && (
                <ol className="flex flex-col pb-2">
                  {[...game.points].reverse().map((point, row) => (
                    <PointRow
                      key={game.points.length - row}
                      match={match}
                      point={point}
                      first={row === 0}
                      last={row === game.points.length - 1}
                    />
                  ))}
                </ol>
              )}
            </div>
          )
        })}
      </section>
      {newestFirst.length > limit && (
        <button
          type="button"
          onClick={() => setLimit((n) => n + PAGE)}
          className="box-border h-12 rounded-[14px] border border-edge bg-card text-sm font-bold"
        >
          Show earlier games
        </button>
      )}
    </>
  )
}

function PointRow({
  match,
  point,
  first,
  last,
}: {
  match: Match
  point: TimelinePoint
  first: boolean
  last: boolean
}) {
  const sideIndex = match.sides.findIndex((s) => s.id === point.sideId)
  const won = point.wins ? `${point.wins[0].toUpperCase()}${point.wins.slice(1)} to ` : ''
  // In singles the side already names the player, except the one who lost it.
  const player = playerNameFor(match, point.playerId)
  const ownPoint = match.players.find((p) => p.member.id === point.playerId)?.side_id === point.sideId
  const detail = [
    point.pointKind && POINT_KIND[point.pointKind],
    player && !(singlesPlayers(match) && ownPoint) && player,
    point.serverSideId && `${sideLabel(match, point.serverSideId)} served`,
    point.secondServe && point.pointKind !== 'double_fault' && 'Second serve',
  ].filter(Boolean)
  return (
    <li className="grid grid-cols-[44px_32px_minmax(0,1fr)_auto] items-stretch gap-x-2.5 pr-3 pl-1.5">
      <span className="flex items-center justify-end text-[13px] text-muted-foreground tabular-nums">
        {clock(point.occurredAt)}
      </span>
      <span className="flex flex-col items-center">
        <span className={cn('w-0.5 flex-1', !first && 'bg-border')} />
        <span className="flex size-7 items-center justify-center rounded-full bg-muted">
          <SideSwatch side={match.sides[sideIndex]} index={sideIndex} size={12} />
        </span>
        <span className={cn('w-0.5 flex-1', !last && 'bg-border')} />
      </span>
      <span className="flex min-w-0 flex-col justify-center gap-px py-2.5">
        <span className={cn('text-[15px]', point.wins ? 'font-bold' : 'font-semibold')}>
          {won}
          {sideLabel(match, point.sideId)}
        </span>
        {detail.length > 0 && <span className="text-[13px] text-muted-foreground">{detail.join(' · ')}</span>}
      </span>
      {point.score && (
        <span className="flex items-center font-display text-base font-extrabold whitespace-nowrap tabular-nums">
          {point.score[0]}–{point.score[1]}
        </span>
      )}
    </li>
  )
}
