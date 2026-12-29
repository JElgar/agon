import { useState } from 'react'
import { Undo2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { useLiveQueue, useUndoLastLiveEvent, useUndoTargetSeq } from '@/hooks/useLiveScore'

/**
 * "Undo" for the live scoring screens: removes the last recorded event,
 * whether it's still on this device or already uploaded. Only the last one,
 * which is the only correction the server supports.
 *
 * Renders nothing until there is something to undo. Confirms first, since
 * there's no redo.
 */
export function UndoLastEventButton({ matchId }: { matchId: string }) {
  const [confirmOpen, setConfirmOpen] = useState(false)
  const undo = useUndoLastLiveEvent(matchId)

  const seq = useUndoTargetSeq(matchId).data
  const { record } = useLiveQueue(matchId)

  if (!seq && !record?.events.some((e) => !e.undone)) return null

  return (
    <>
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="text-muted-foreground"
        onClick={() => setConfirmOpen(true)}
      >
        <Undo2 className="size-3.5" /> Undo last
      </Button>

      <Dialog open={confirmOpen} onOpenChange={(open) => !undo.isPending && setConfirmOpen(open)}>
        <DialogContent className="max-w-sm text-center sm:text-center">
          <DialogHeader className="text-center sm:text-center">
            <DialogTitle>Undo the last event?</DialogTitle>
          </DialogHeader>
          <p className="text-sm text-muted-foreground">
            This removes the most recently recorded event for good — there's no redo.
          </p>
          {undo.isError && (
            <p className="text-xs text-destructive">{(undo.error as Error).message}</p>
          )}
          <div className="mt-2 flex flex-col gap-2">
            <Button
              type="button"
              variant="destructive"
              disabled={undo.isPending}
              onClick={() => undo.mutate(seq, { onSuccess: () => setConfirmOpen(false) })}
            >
              {undo.isPending ? 'Undoing…' : 'Yes, undo it'}
            </Button>
            <Button
              type="button"
              variant="outline"
              disabled={undo.isPending}
              onClick={() => setConfirmOpen(false)}
            >
              Cancel
            </Button>
          </div>
        </DialogContent>
      </Dialog>
    </>
  )
}
