import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useNavigate, useParams } from 'react-router-dom'
import { useQuery } from '@tanstack/react-query'
import { ChevronLeft, Circle, Download, Square, Trash2 } from 'lucide-react'
import { UploadRecordingCard } from '@/components/agon/UploadRecordingCard'
import { Button } from '@/components/ui/button'
import { useCurrentUserId } from '@/hooks/useCurrentUserId'
import { useMatchQuery } from '@/hooks/useMatch'
import { useMatchScore } from '@/hooks/useMatchScore'
import { useMatchVideos } from '@/hooks/useMatchVideos'
import { canManageMatch } from '@/lib/members'
import {
  assembleRecording,
  deleteRecording,
  getRecordingMeta,
} from '@/lib/recording/chunkStore'
import { overlayForMatch } from '@/lib/recording/matchOverlay'
import {
  MatchRecorder,
  recordingSupported,
  type RecorderStatus,
} from '@/lib/recording/matchRecorder'
import type { OverlayState } from '@/lib/recording/overlay'

const IDLE: RecorderStatus = { phase: 'idle', startedAt: null, bytes: 0, chunks: 0, wakeLockHeld: false }

function formatElapsed(ms: number): string {
  const total = Math.floor(ms / 1000)
  const h = Math.floor(total / 3600)
  const m = String(Math.floor((total % 3600) / 60)).padStart(2, '0')
  const s = String(total % 60).padStart(2, '0')
  return h > 0 ? `${h}:${m}:${s}` : `${m}:${s}`
}

function formatSize(bytes: number): string {
  return bytes > 1e9 ? `${(bytes / 1e9).toFixed(2)} GB` : `${(bytes / 1e6).toFixed(0)} MB`
}

async function downloadRecording(matchId: string) {
  const blob = await assembleRecording(matchId)
  if (!blob) return
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob)
  a.download = `agon-match-${matchId}.${blob.type.includes('mp4') ? 'mp4' : 'webm'}`
  document.body.appendChild(a)
  a.click()
  a.remove()
}

/**
 * Records a match with the camera, burning the live score onto the video
 * on this device. Live streaming isn't possible from a browser, so the
 * recording is saved here as it goes and used after the match.
 */
export function MatchRecordingPage() {
  const { matchId } = useParams()
  const navigate = useNavigate()
  const currentUserId = useCurrentUserId()
  const matchQuery = useMatchQuery(matchId)
  const match = matchQuery.data
  const scoreQuery = useMatchScore(matchId, { refetchInterval: 5000 })

  const [status, setStatus] = useState<RecorderStatus>(IDLE)
  const [confirmingReplace, setConfirmingReplace] = useState(false)
  const uploadedVideo = !!useMatchVideos(matchId).data?.length
  const [now, setNow] = useState(() => Date.now())
  const recorderRef = useRef<MatchRecorder | null>(null)
  const previewRef = useRef<HTMLDivElement | null>(null)

  // The recorder reads the overlay every frame, so it gets a ref rather than
  // state that would rebuild it.
  const overlayRef = useRef<OverlayState | null>(null)
  useEffect(() => {
    if (match) overlayRef.current = overlayForMatch(match, scoreQuery.data)
    const id = setInterval(() => {
      // Keeps the football clock moving between polls.
      if (match) overlayRef.current = overlayForMatch(match, scoreQuery.data)
    }, 1000)
    return () => clearInterval(id)
  }, [match, scoreQuery.data])

  useEffect(() => {
    if (status.phase !== 'recording') return
    const id = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(id)
  }, [status.phase])

  const savedQuery = useQuery({
    queryKey: ['match-recording', matchId, status.phase],
    enabled: !!matchId && status.phase !== 'recording' && status.phase !== 'starting',
    queryFn: () => getRecordingMeta(matchId!),
  })

  useEffect(() => () => recorderRef.current?.dispose(), [])

  const start = useCallback(async () => {
    if (!matchId) return
    const recorder = new MatchRecorder({
      matchId,
      getOverlay: () =>
        overlayRef.current ?? {
          home: 'Home',
          away: 'Away',
          homeScore: 0,
          awayScore: 0,
          clock: '',
        },
      onStatus: setStatus,
    })
    recorderRef.current = recorder
    await recorder.start()
    const canvas = recorder.previewCanvas
    if (canvas && previewRef.current) {
      canvas.className = 'w-full max-h-[65vh] rounded-xl bg-black object-contain'
      previewRef.current.replaceChildren(canvas)
    }
  }, [matchId])

  const supported = useMemo(() => recordingSupported(), [])

  if (!matchId) return null
  if (matchQuery.isLoading) {
    return <div className="mx-auto h-64 max-w-xl animate-pulse rounded-xl border bg-card" aria-hidden />
  }
  if (!match) {
    return <p className="py-16 text-center text-muted-foreground">Couldn't load this match.</p>
  }
  if (!canManageMatch(match, currentUserId)) {
    return (
      <p className="py-16 text-center text-muted-foreground">
        Only the match owner or an admin can record it.
      </p>
    )
  }

  const recording = status.phase === 'recording'
  const busy = recording || status.phase === 'starting' || status.phase === 'stopping'
  const saved = savedQuery.data
  const hasSaved = !!saved && saved.bytes > 0
  const interrupted = hasSaved && !saved.finishedAt

  return (
    <div className="mx-auto flex max-w-xl flex-col gap-4 pb-8">
      <div className="flex items-center gap-2">
        <Button
          variant="ghost"
          size="icon"
          aria-label="Back"
          disabled={busy}
          onClick={() => navigate(`/matches/${matchId}`)}
        >
          <ChevronLeft className="size-5" />
        </Button>
        <h1 className="text-lg font-semibold">Record match</h1>
      </div>

      {!supported && (
        <p className="rounded-xl border bg-card p-4 text-sm">
          This browser can't record video here. Try Chrome on your phone, or Safari 26 or later.
        </p>
      )}

      {supported && (
        <>
          <p className="text-sm text-muted-foreground">
            The score is added to the video on this phone as you record. Live streaming isn't
            supported on the web, so the video is saved here and used after the match. Keep this
            screen open: it stays awake while recording, and leaving the page stops the recording.
          </p>

          <div ref={previewRef} className={busy || status.phase === 'stopped' ? '' : 'hidden'} />

          {recording && (
            <div className="flex items-center justify-between rounded-xl border bg-card px-4 py-3 text-sm">
              <span className="flex items-center gap-2 font-medium text-red-600">
                <Circle className="size-3 animate-pulse fill-current" />
                {formatElapsed(now - (status.startedAt ?? now))}
              </span>
              <span className="text-muted-foreground">
                {formatSize(status.bytes)} saved{status.wakeLockHeld ? '' : ' · screen may lock'}
              </span>
            </div>
          )}

          {status.error && (
            <p role="alert" className="rounded-xl border border-destructive/40 bg-destructive/10 p-4 text-sm">
              {status.error}
            </p>
          )}

          {!busy && !confirmingReplace && (
            <Button size="lg" onClick={() => (hasSaved ? setConfirmingReplace(true) : void start())}>
              <Circle className="size-4 fill-current" />
              {hasSaved ? 'Start a new recording' : 'Start recording'}
            </Button>
          )}
          {!busy && confirmingReplace && (
            <div className="flex flex-col gap-3 rounded-xl border border-destructive/40 bg-destructive/10 p-4">
              <p className="text-sm">
                {uploadedVideo
                  ? "This match already has a video on YouTube. Recording again replaces the copy saved on this phone."
                  : "The saved recording hasn't been uploaded. Recording again deletes it, so upload or download it first if you want to keep it."}
              </p>
              <div className="flex gap-2">
                <Button
                  variant="destructive"
                  onClick={() => {
                    setConfirmingReplace(false)
                    void start()
                  }}
                >
                  Replace and record
                </Button>
                <Button variant="ghost" onClick={() => setConfirmingReplace(false)}>
                  Cancel
                </Button>
              </div>
            </div>
          )}
          {recording && (
            <Button size="lg" variant="destructive" onClick={() => void recorderRef.current?.stop()}>
              <Square className="size-4 fill-current" /> Stop recording
            </Button>
          )}

          {!busy && hasSaved && <UploadRecordingCard matchId={matchId} matchName={match.name} />}

          {!busy && hasSaved && (
            <div className="flex flex-col gap-3 rounded-xl border bg-card p-4">
              <div>
                <p className="font-medium">
                  {interrupted ? 'Recording stopped early' : 'Saved recording'}
                </p>
                <p className="text-sm text-muted-foreground">
                  {formatSize(saved.bytes)} from {new Date(saved.startedAt).toLocaleString()}.
                  {interrupted && " The page closed before it finished, but what was saved is here."}
                </p>
              </div>
              <div className="flex gap-2">
                <Button variant="outline" onClick={() => void downloadRecording(matchId)}>
                  <Download className="size-4" /> Download
                </Button>
                <Button
                  variant="ghost"
                  onClick={async () => {
                    await deleteRecording(matchId)
                    await savedQuery.refetch()
                  }}
                >
                  <Trash2 className="size-4" /> Delete
                </Button>
              </div>
            </div>
          )}
        </>
      )}
    </div>
  )
}
