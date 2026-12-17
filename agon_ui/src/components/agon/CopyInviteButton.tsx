import { useEffect, useState } from 'react'
import { Check, Link2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { inviteLink, shareOrCopyLink } from '@/lib/members'
import { cn } from '@/lib/utils'

/**
 * Copies a not-yet-accepted player's single-use invite link
 * (`/invite/:token`) to the clipboard, with a native share-sheet fallback on
 * devices that support it, showing a transient "Copied!" confirmation.
 */
export function CopyInviteButton({
  token,
  className,
}: {
  token: string
  className?: string
}) {
  const [copied, setCopied] = useState(false)

  // Auto-reset the "Copied!" label so the button returns to its default state.
  useEffect(() => {
    if (!copied) return
    const id = setTimeout(() => setCopied(false), 2000)
    return () => clearTimeout(id)
  }, [copied])

  const share = async () => {
    const url = inviteLink(token)
    if (await shareOrCopyLink(url)) setCopied(true)
  }

  return (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      className={cn('h-7 gap-1 px-2 text-xs', className)}
      onClick={share}
    >
      {copied ? (
        <>
          <Check className="size-3" /> Copied!
        </>
      ) : (
        <>
          <Link2 className="size-3" /> Copy invite
        </>
      )}
    </Button>
  )
}
