import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Loader2 } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import { Button } from '@/components/ui/button'
import { matchVideoQueryKey, useMatchVideo } from '@/hooks/useMatchVideo'

/**
 * The match's recording, embedded from YouTube once it has finished
 * processing. Renders nothing for a match with no video.
 */
export function MatchVideoCard({ matchId, canManage }: { matchId: string; canManage: boolean }) {
  const queryClient = useQueryClient()
  const { data: video } = useMatchVideo(matchId)

  const remove = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.DELETE('/matches/{match_id}/video', {
        params: { path: { match_id: matchId } },
      })
      if (error) throw new Error('Failed to remove video')
    },
    onSuccess: () => queryClient.setQueryData(matchVideoQueryKey(matchId), null),
  })

  if (!video) return null

  const watchUrl = `https://www.youtube.com/watch?v=${video.video_id}`
  // A private video only plays for people signed in as its owner.
  const embeddable = video.status === 'ready' && video.privacy_status !== 'private'

  return (
    <section className="flex flex-col gap-3 rounded-2xl border bg-card p-4">
      <h2 className="font-semibold">Match video</h2>
      {embeddable && (
        <div className="aspect-video overflow-hidden rounded-xl bg-black">
          <iframe
            className="size-full"
            src={`https://www.youtube.com/embed/${video.video_id}`}
            title="Match video"
            allow="encrypted-media; picture-in-picture; fullscreen"
            allowFullScreen
            loading="lazy"
          />
        </div>
      )}
      {video.status === 'processing' && (
        <p className="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2 className="size-4 shrink-0 animate-spin" /> YouTube is still processing this video. It
          will appear here when it's ready.
        </p>
      )}
      {video.status === 'failed' && (
        <p className="text-sm text-muted-foreground">YouTube couldn't process this video.</p>
      )}
      {video.status === 'ready' && video.privacy_status === 'private' && (
        <p className="text-sm text-muted-foreground">
          This video is private on YouTube, so it can't be shown here. Make it unlisted or public
          on YouTube to share it.
        </p>
      )}
      <div className="flex items-center gap-3 text-sm">
        <a href={watchUrl} target="_blank" rel="noreferrer" className="font-medium text-primary underline-offset-4 hover:underline">
          Open on YouTube
        </a>
        {canManage && (
          <Button variant="ghost" size="sm" disabled={remove.isPending} onClick={() => remove.mutate()}>
            Remove from match
          </Button>
        )}
      </div>
    </section>
  )
}
