import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Loader2 } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import { Button } from '@/components/ui/button'
import { matchVideosQueryKey, useMatchVideos, type MatchVideo } from '@/hooks/useMatchVideos'

/**
 * The match's videos, each embedded from its host once it is playable.
 * Renders nothing for a match with no videos.
 */
export function MatchVideoCard({ matchId, canManage }: { matchId: string; canManage: boolean }) {
  const queryClient = useQueryClient()
  const { data: videos } = useMatchVideos(matchId)

  const remove = useMutation({
    mutationFn: async (videoId: string) => {
      const { error } = await fetchClient.DELETE('/matches/{match_id}/videos/{video_id}', {
        params: { path: { match_id: matchId, video_id: videoId } },
      })
      if (error) throw new Error('Failed to remove video')
      return videoId
    },
    onSuccess: (videoId) =>
      queryClient.setQueryData<MatchVideo[]>(matchVideosQueryKey(matchId), (old) =>
        old?.filter((v) => v.id !== videoId),
      ),
  })

  if (!videos?.length) return null

  return (
    <section className="flex flex-col gap-4 rounded-2xl border bg-card p-4">
      <h2 className="font-semibold">{videos.length > 1 ? 'Match videos' : 'Match video'}</h2>
      {videos.map((video) => (
        <VideoItem
          key={video.id}
          video={video}
          canManage={canManage}
          removing={remove.isPending && remove.variables === video.id}
          onRemove={() => remove.mutate(video.id)}
        />
      ))}
    </section>
  )
}

function VideoItem({
  video,
  canManage,
  removing,
  onRemove,
}: {
  video: MatchVideo
  canManage: boolean
  removing: boolean
  onRemove: () => void
}) {
  const { source } = video
  // Only YouTube today. A private YouTube video only plays for its owner.
  const embeddable =
    video.status === 'ready' && source.type === 'Youtube' && source.privacy_status !== 'private'

  return (
    <div className="flex flex-col gap-3">
      {embeddable && (
        <div className="aspect-video overflow-hidden rounded-xl bg-black">
          <iframe
            className="size-full"
            src={`https://www.youtube.com/embed/${source.video_id}`}
            title="Match video"
            allow="encrypted-media; picture-in-picture; fullscreen"
            allowFullScreen
            loading="lazy"
          />
        </div>
      )}
      {video.status === 'processing' && (
        <p className="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2 className="size-4 shrink-0 animate-spin" /> YouTube is still processing this
          video. It will appear here when it's ready.
        </p>
      )}
      {video.status === 'failed' && (
        <p className="text-sm text-muted-foreground">YouTube couldn't process this video.</p>
      )}
      {video.status === 'ready' && source.privacy_status === 'private' && (
        <p className="text-sm text-muted-foreground">
          This video is private on YouTube, so it can't be shown here. Make it unlisted or public
          on YouTube to share it.
        </p>
      )}
      <div className="flex items-center gap-3 text-sm">
        <a
          href={`https://www.youtube.com/watch?v=${source.video_id}`}
          target="_blank"
          rel="noreferrer"
          className="font-medium text-primary underline-offset-4 hover:underline"
        >
          Open on YouTube
        </a>
        {canManage && (
          <Button variant="ghost" size="sm" disabled={removing} onClick={onRemove}>
            Remove from match
          </Button>
        )}
      </div>
    </div>
  )
}
