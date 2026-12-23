import { useState } from 'react'
import { CloudOff, TriangleAlert } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { useLiveContext, useLiveQueue } from '@/hooks/useLiveScore'
import { useOnlineStatus } from '@/hooks/useOnlineStatus'
import { discardQueue, retryUpload } from '@/lib/liveQueue'

/** Says so when scoring is saved on this device but not uploaded. Shows
 *  nothing for an upload that is simply on its way. */
export function LiveQueueStatus({ matchId }: { matchId: string }) {
  const ctx = useLiveContext()
  const { record, waiting } = useLiveQueue(matchId)
  const isOnline = useOnlineStatus()
  const [confirmDiscard, setConfirmDiscard] = useState(false)

  const count = record?.events.length ?? 0
  if (!count) return null
  const changes = count === 1 ? '1 change' : `${count} changes`

  if (record?.error) {
    return (
      <div role="alert" className="flex flex-col gap-2 rounded-xl border border-destructive/30 bg-destructive/10 px-4 py-3 text-sm">
        <p className="flex items-start gap-2">
          <TriangleAlert className="mt-0.5 size-4 shrink-0 text-destructive" />
          <span>
            {confirmDiscard
              ? `Discard ${changes}? The score goes back to the last one uploaded.`
              : `${changes} couldn't be uploaded: ${record.error}`}
          </span>
        </p>
        <div className="flex justify-end gap-2">
          {confirmDiscard ? (
            <>
              <Button size="sm" variant="outline" onClick={() => setConfirmDiscard(false)}>
                Keep
              </Button>
              <Button
                size="sm"
                variant="destructive"
                onClick={() => {
                  setConfirmDiscard(false)
                  void discardQueue(ctx, matchId)
                }}
              >
                Discard
              </Button>
            </>
          ) : (
            <>
              <Button size="sm" variant="ghost" onClick={() => setConfirmDiscard(true)}>
                Discard
              </Button>
              <Button size="sm" variant="outline" onClick={() => retryUpload(ctx, matchId)}>
                Try again
              </Button>
            </>
          )}
        </div>
      </div>
    )
  }

  if (isOnline && !waiting) return null
  return (
    <p role="status" className="flex items-center gap-2 rounded-xl border bg-muted px-4 py-2.5 text-sm">
      <CloudOff className="size-4 shrink-0 text-muted-foreground" />
      <span>
        {changes} saved on this device. {count === 1 ? "It'll" : "They'll"} upload when you're back online.
      </span>
    </p>
  )
}
