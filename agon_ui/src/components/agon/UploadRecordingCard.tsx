import { useState } from 'react'
import { Link } from 'react-router-dom'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Upload } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import { Button } from '@/components/ui/button'
import { matchVideoQueryKey, useMatchVideo } from '@/hooks/useMatchVideo'
import { assembleRecording } from '@/lib/recording/chunkStore'
import { UploadError, uploadToYoutube } from '@/lib/recording/youtubeUpload'

type Privacy = 'unlisted' | 'public'

async function sendRecording(
  matchId: string,
  title: string,
  privacy: Privacy,
  onProgress: (fraction: number) => void,
) {
  const file = await assembleRecording(matchId)
  if (!file) throw new UploadError('There is no saved recording to upload.')

  const { data: session, response } = await fetchClient.POST('/matches/{match_id}/video/upload-session', {
    params: { path: { match_id: matchId } },
    body: { privacy, title, content_type: file.type, content_length: file.size },
  })
  if (response.status === 409) {
    throw new UploadError('Connect YouTube again, then retry.')
  }
  if (!session) throw new UploadError("Couldn't start the upload on YouTube.")

  const videoId = await uploadToYoutube(session.upload_url, file, (sent, total) => onProgress(sent / total))

  const { error } = await fetchClient.POST('/matches/{match_id}/video', {
    params: { path: { match_id: matchId } },
    body: { video_id: videoId },
  })
  if (error) throw new UploadError('The video uploaded, but it could not be added to the match.')
}

/**
 * Uploads the saved recording to the signed-in user's own YouTube channel and
 * attaches it to the match. Needs YouTube to be connected first.
 */
export function UploadRecordingCard({ matchId, matchName }: { matchId: string; matchName: string }) {
  const queryClient = useQueryClient()
  const [privacy, setPrivacy] = useState<Privacy>('unlisted')
  const [progress, setProgress] = useState(0)
  const existing = useMatchVideo(matchId)

  const connection = useQuery({
    queryKey: ['youtube-connection'],
    queryFn: async () => {
      const { data, error } = await fetchClient.GET('/youtube/connection')
      if (error || !data) throw new Error('Failed to load YouTube connection status')
      return data
    },
  })

  const upload = useMutation({
    mutationFn: () => {
      setProgress(0)
      return sendRecording(matchId, matchName, privacy, setProgress)
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey: matchVideoQueryKey(matchId) }),
  })

  if (connection.isLoading || existing.isLoading) return null

  if (!connection.data?.connected) {
    return (
      <div className="flex flex-col gap-2 rounded-xl border bg-card p-4">
        <p className="font-medium">Upload to YouTube</p>
        <p className="text-sm text-muted-foreground">
          Connect your YouTube channel to upload this recording and show it on the match page.
        </p>
        <Button asChild variant="outline" className="self-start">
          <Link to="/settings/youtube">Connect YouTube</Link>
        </Button>
      </div>
    )
  }

  if (upload.isSuccess || existing.data) {
    return (
      <div className="flex flex-col gap-2 rounded-xl border bg-card p-4">
        <p className="font-medium">{upload.isSuccess ? 'Uploaded to YouTube' : 'Already on YouTube'}</p>
        <p className="text-sm text-muted-foreground">
          The video is on the match page once YouTube has processed it.
        </p>
        <div className="flex gap-2">
          <Button asChild variant="outline">
            <Link to={`/matches/${matchId}`}>Go to match</Link>
          </Button>
          {!upload.isSuccess && (
            <Button variant="ghost" onClick={() => upload.mutate()}>
              Upload this one instead
            </Button>
          )}
        </div>
      </div>
    )
  }

  return (
    <div className="flex flex-col gap-3 rounded-xl border bg-card p-4">
      <div>
        <p className="font-medium">Upload to YouTube</p>
        <p className="text-sm text-muted-foreground">
          Goes to your channel, {connection.data.channel_title}. Keep this page open while it uploads.
        </p>
      </div>
      <label className="flex items-center gap-2 text-sm">
        Who can watch
        <select
          className="rounded-md border bg-background px-2 py-1"
          value={privacy}
          disabled={upload.isPending}
          onChange={(e) => setPrivacy(e.target.value as Privacy)}
        >
          <option value="unlisted">Anyone with the link</option>
          <option value="public">Public</option>
        </select>
      </label>
      {upload.isPending && (
        <div className="flex flex-col gap-1">
          <div className="h-2 overflow-hidden rounded-full bg-muted">
            <div className="h-full bg-primary transition-[width]" style={{ width: `${Math.round(progress * 100)}%` }} />
          </div>
          <p className="text-xs text-muted-foreground">{Math.round(progress * 100)}% uploaded</p>
        </div>
      )}
      {upload.isError && (
        <p role="alert" className="text-sm text-destructive">
          {upload.error instanceof UploadError ? upload.error.message : 'The upload failed.'}
        </p>
      )}
      <Button className="self-start" disabled={upload.isPending} onClick={() => upload.mutate()}>
        <Upload className="size-4" /> {upload.isError ? 'Try again' : 'Upload'}
      </Button>
    </div>
  )
}
