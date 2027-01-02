import type { components } from '@/types/api'
import { Avatar } from '@/components/agon/Avatar'
import { cn } from '@/lib/utils'

type MatchSide = components['schemas']['MatchSide']

/** Whether a side is shown by its players' pictures in place of a kit colour. */
export function showsPlayerPictures(side: MatchSide | undefined): boolean {
  return !!side?.identified_by_players && !!side.roster_preview?.length
}

/** A small side's players as overlapping profile pictures, `size` px each. */
export function SidePlayers({ side, size, className }: { side?: MatchSide; size: number; className?: string }) {
  return (
    <span className={cn('flex shrink-0', className)}>
      {side?.roster_preview?.map((player, i) => (
        <Avatar
          key={player.user_id ?? player.name}
          name={player.name}
          imageUrl={player.avatar_url}
          imagePx={size}
          className={cn('box-content border-2 border-card', i > 0 && '-ml-1.5')}
          style={{ width: size - 4, height: size - 4, fontSize: Math.round(size * 0.36) }}
        />
      ))}
    </span>
  )
}
