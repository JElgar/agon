import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'
import { initials as toInitials } from '@/lib/members'
import { sizedImageUrl } from '@/lib/images'

const avatarVariants = cva(
  'inline-flex shrink-0 items-center justify-center rounded-full bg-accent font-medium text-accent-foreground select-none',
  {
    variants: {
      size: {
        sm: 'size-5 text-[8px]',
        md: 'size-7 text-[10px]',
        lg: 'size-9 text-xs',
        xl: 'size-16 text-xl',
      },
      ring: {
        none: '',
        winner: 'ring-2 ring-primary',
        you: 'ring-2 ring-primary',
      },
    },
    defaultVariants: {
      size: 'md',
      ring: 'none',
    },
  },
)

export interface AvatarProps
  extends React.HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof avatarVariants> {
  /** Display name; initials are derived from it when `imageUrl` is absent. */
  name: string
  /** Optional profile image; falls back to initials when not provided. */
  imageUrl?: string
  /**
   * CSS pixels the avatar is drawn at, for picking the image variant. Defaults
   * to the `size` variant's width; pass it when `className` overrides the size.
   */
  imagePx?: number
}

/** Width in CSS px of each `size` variant (keep in step with `avatarVariants`). */
const SIZE_PX = { sm: 20, md: 28, lg: 36, xl: 64 } as const

/**
 * Circular avatar showing a profile image, or the person's initials on a tinted
 * background. Sizes and an optional accent ring (e.g. to mark a match winner or
 * "you") match the Agon feed/detail mockups.
 */
export function Avatar({
  name,
  imageUrl,
  imagePx,
  size,
  ring,
  className,
  ...props
}: AvatarProps) {
  return (
    <span
      className={cn(avatarVariants({ size, ring }), 'overflow-hidden', className)}
      title={name}
      {...props}
    >
      {imageUrl ? (
        <img
          // Variants fit the whole upload within size × size, and object-cover
          // then crops it to a square, so a non-square photo's short side is
          // what fills the circle: ask for twice the width to stay sharp for
          // uploads up to 2:1.
          src={sizedImageUrl(imageUrl, 2 * (imagePx ?? SIZE_PX[size ?? 'md']))}
          alt={name}
          className="size-full object-cover"
          loading="lazy"
        />
      ) : (
        // Decorative shorthand for `name`, not additional information —
        // hidden from the accessible-name computation.
        <span aria-hidden="true">{toInitials(name)}</span>
      )}
    </span>
  )
}
