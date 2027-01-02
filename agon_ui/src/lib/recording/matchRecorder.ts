import {
  appendChunk,
  beginRecording,
  finishRecording,
  recordingStorageSupported,
} from './chunkStore'
import { drawScoreOverlay, type OverlayState } from './overlay'

export type RecorderPhase = 'idle' | 'starting' | 'recording' | 'stopping' | 'stopped' | 'error'

export interface RecorderStatus {
  phase: RecorderPhase
  startedAt: number | null
  bytes: number
  chunks: number
  /** Why recording ended early or couldn't start, in words for the user. */
  error?: string
  wakeLockHeld: boolean
}

export interface MatchRecorderOptions {
  matchId: string
  fps?: number
  videoBitsPerSecond?: number
  /** How often the recorder hands over a chunk to be saved. */
  chunkMs?: number
  recordAudio?: boolean
  /** Called every frame, so it should be cheap. */
  getOverlay: () => OverlayState
  onStatus: (status: RecorderStatus) => void
}

/**
 * WebM first: Chrome and Firefox honour `timeslice` for it, so chunks reach
 * IndexedDB steadily. Android Chrome's MP4 recorder was seen to emit only a
 * couple of huge chunks per recording, which would defeat saving as we go.
 * Safari can't record WebM, so MP4 stays as the fallback there.
 */
export function pickRecordingMimeType(): string | null {
  if (typeof MediaRecorder === 'undefined') return null
  const candidates = [
    'video/webm;codecs=vp9,opus',
    'video/webm;codecs=vp8,opus',
    'video/webm',
    'video/mp4;codecs=avc1.42E01E,mp4a.40.2',
    'video/mp4',
  ]
  return candidates.find((m) => MediaRecorder.isTypeSupported(m)) ?? null
}

export function recordingSupported(): boolean {
  return (
    typeof navigator !== 'undefined' &&
    !!navigator.mediaDevices?.getUserMedia &&
    typeof HTMLCanvasElement !== 'undefined' &&
    typeof HTMLCanvasElement.prototype.captureStream === 'function' &&
    recordingStorageSupported() &&
    pickRecordingMimeType() !== null
  )
}

/**
 * Records the camera with the live score drawn over it. Frames are composited
 * on a canvas, the canvas stream feeds a `MediaRecorder`, and every chunk is
 * saved to IndexedDB straight away (see `chunkStore`).
 */
export class MatchRecorder {
  private readonly fps: number
  private readonly chunkMs: number
  private readonly bitrate: number
  private status: RecorderStatus = {
    phase: 'idle',
    startedAt: null,
    bytes: 0,
    chunks: 0,
    wakeLockHeld: false,
  }
  private camera: MediaStream | null = null
  private recorder: MediaRecorder | null = null
  private video: HTMLVideoElement | null = null
  private canvas: HTMLCanvasElement | null = null
  private ctx: CanvasRenderingContext2D | null = null
  private raf = 0
  private hiddenTimer: ReturnType<typeof setInterval> | null = null
  private lastDraw = 0
  private wake: WakeLockSentinel | null = null
  private writes: Promise<void> = Promise.resolve()
  private onVisibility = () => {
    if (!document.hidden) void this.acquireWakeLock()
  }

  private readonly options: MatchRecorderOptions

  constructor(options: MatchRecorderOptions) {
    this.options = options
    this.fps = options.fps ?? 30
    this.chunkMs = options.chunkMs ?? 5000
    this.bitrate = options.videoBitsPerSecond ?? 2_500_000
  }

  /** The canvas showing exactly what is being recorded; mount it for a preview. */
  get previewCanvas(): HTMLCanvasElement | null {
    return this.canvas
  }

  private update(patch: Partial<RecorderStatus>) {
    this.status = { ...this.status, ...patch }
    this.options.onStatus(this.status)
  }

  async start(): Promise<void> {
    if (this.status.phase !== 'idle' && this.status.phase !== 'stopped' && this.status.phase !== 'error') return
    const mimeType = pickRecordingMimeType()
    if (!mimeType) {
      this.update({ phase: 'error', error: "This browser can't record video." })
      return
    }
    this.update({ phase: 'starting', error: undefined, bytes: 0, chunks: 0, startedAt: null })

    try {
      this.camera = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: { ideal: 'environment' }, frameRate: { ideal: this.fps } },
        audio: this.options.recordAudio ?? true,
      })
    } catch (e) {
      const denied = e instanceof DOMException && e.name === 'NotAllowedError'
      this.update({
        phase: 'error',
        error: denied
          ? 'Camera access was blocked. Allow camera and microphone for this site and try again.'
          : "Couldn't open the camera.",
      })
      return
    }

    const video = document.createElement('video')
    video.muted = true
    video.playsInline = true
    video.srcObject = this.camera
    await video.play().catch(() => undefined)
    if (!video.videoWidth) {
      await new Promise<void>((resolve) => {
        video.addEventListener('loadedmetadata', () => resolve(), { once: true })
      })
    }
    this.video = video

    // The canvas takes the camera's own size so nothing is stretched, whether
    // the phone is held portrait or landscape. It stays fixed from here on:
    // an encoder can't change resolution mid-recording.
    const canvas = document.createElement('canvas')
    canvas.width = video.videoWidth || 1280
    canvas.height = video.videoHeight || 720
    this.canvas = canvas
    this.ctx = canvas.getContext('2d')

    const output = canvas.captureStream(this.fps)
    this.camera.getAudioTracks().forEach((t) => output.addTrack(t))
    this.camera.getVideoTracks().forEach((t) =>
      t.addEventListener('ended', () => void this.stop('The camera stopped, so recording ended.')),
    )

    let recorder: MediaRecorder
    try {
      recorder = new MediaRecorder(output, { mimeType, videoBitsPerSecond: this.bitrate })
    } catch {
      this.releaseCamera()
      this.update({ phase: 'error', error: "This browser couldn't start recording." })
      return
    }
    this.recorder = recorder
    await beginRecording(this.options.matchId, recorder.mimeType || mimeType)

    recorder.ondataavailable = (ev) => {
      if (!ev.data.size) return
      this.writes = this.writes
        .then(async () => {
          const bytes = await appendChunk(this.options.matchId, ev.data)
          this.update({ bytes, chunks: this.status.chunks + 1 })
        })
        .catch(() => {
          void this.stop("The phone ran out of space to save the recording, so it stopped.")
        })
    }
    recorder.onerror = () => void this.stop('Recording failed unexpectedly.')

    this.startDrawing()
    recorder.start(this.chunkMs)
    document.addEventListener('visibilitychange', this.onVisibility)
    await this.acquireWakeLock()
    this.update({ phase: 'recording', startedAt: Date.now() })
  }

  /** Stops recording and finalises what was saved. `reason` marks an early stop. */
  async stop(reason?: string): Promise<void> {
    if (this.status.phase !== 'recording' && this.status.phase !== 'starting') return
    this.update({ phase: 'stopping' })
    const recorder = this.recorder
    if (recorder && recorder.state !== 'inactive') {
      await new Promise<void>((resolve) => {
        recorder.addEventListener('stop', () => resolve(), { once: true })
        recorder.stop()
      })
    }
    await this.writes
    await finishRecording(this.options.matchId)
    this.teardown()
    this.update(reason ? { phase: 'error', error: reason } : { phase: 'stopped' })
  }

  /** Releases the camera and timers without touching saved chunks. */
  dispose(): void {
    if (this.recorder && this.recorder.state !== 'inactive') this.recorder.stop()
    this.teardown()
  }

  private teardown() {
    cancelAnimationFrame(this.raf)
    if (this.hiddenTimer) clearInterval(this.hiddenTimer)
    this.hiddenTimer = null
    document.removeEventListener('visibilitychange', this.onVisibility)
    this.releaseCamera()
    void this.wake?.release().catch(() => undefined)
    this.wake = null
    this.update({ wakeLockHeld: false })
  }

  private releaseCamera() {
    this.camera?.getTracks().forEach((t) => t.stop())
    this.camera = null
  }

  private async acquireWakeLock() {
    if (!('wakeLock' in navigator) || (this.wake && !this.wake.released)) return
    try {
      this.wake = await navigator.wakeLock.request('screen')
      this.update({ wakeLockHeld: true })
      this.wake.addEventListener('release', () => this.update({ wakeLockHeld: false }))
    } catch {
      this.update({ wakeLockHeld: false })
    }
  }

  /**
   * Visible tabs draw on animation frames. Browsers pause those in hidden
   * tabs, so a timer takes over there to keep the recording moving while
   * the user is in another app (browsers slow timers down in the
   * background, but a recording tab usually keeps running them).
   */
  private startDrawing() {
    const interval = 1000 / this.fps
    const loop = (ts: number) => {
      if (!document.hidden && ts - this.lastDraw >= interval - 2) {
        this.lastDraw = ts
        this.drawFrame()
      }
      this.raf = requestAnimationFrame(loop)
    }
    this.raf = requestAnimationFrame(loop)
    this.hiddenTimer = setInterval(() => {
      if (document.hidden) this.drawFrame()
    }, interval)
  }

  private drawFrame() {
    const { ctx, canvas, video } = this
    if (!ctx || !canvas || !video || video.readyState < 2) return
    // Cover-fit, so a camera that changes shape never distorts the picture.
    const scale = Math.max(canvas.width / video.videoWidth, canvas.height / video.videoHeight)
    const w = video.videoWidth * scale
    const h = video.videoHeight * scale
    ctx.drawImage(video, (canvas.width - w) / 2, (canvas.height - h) / 2, w, h)
    drawScoreOverlay(ctx, canvas.width, canvas.height, this.options.getOverlay())
  }
}
