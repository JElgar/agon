import { cn } from '@/lib/utils'

/**
 * One side's row of a racket score: its figure for each game (or set), bold
 * where it beat the other side's, then the games (or sets) it won. More than
 * three games give way to the total alone where the nearest `@container` is
 * too narrow to leave room for the side's name.
 */
export function GameScores({
  mine,
  theirs,
  total,
  lost,
  live,
  compact,
}: {
  mine: number[]
  theirs: number[]
  total: number
  /** The other side won the match. */
  lost?: boolean
  live?: boolean
  /** The narrower columns of a feed tile. */
  compact?: boolean
}) {
  return (
    <span className="flex shrink-0 items-center font-display tabular-nums">
      <span
        className={cn(
          'contents',
          mine.length > 3 && (compact ? 'hidden @min-[14rem]:contents' : 'hidden @min-[17rem]:contents'),
        )}
      >
        {mine.map((value, i) => (
          <span
            key={i}
            className={cn(
              'text-center',
              compact ? 'w-6 text-sm' : 'w-7 text-base',
              value > (theirs[i] ?? 0) ? 'font-extrabold' : 'font-semibold text-muted-foreground',
            )}
          >
            {value}
          </span>
        ))}
      </span>
      <span
        className={cn(
          'ml-1.5 border-l pl-1 text-right font-extrabold',
          compact ? 'w-6 text-base' : 'w-8 text-xl',
          live && 'text-red-700',
          lost && 'text-muted-foreground',
        )}
      >
        {total}
      </span>
    </span>
  )
}
