/**
 * Local store for in-progress match recordings, in the browser's origin
 * private file system (OPFS). Every chunk the `MediaRecorder` emits is
 * appended to one file as it arrives, so a tab the OS kills mid-match loses
 * at most the last few seconds rather than the whole video. A small JSON
 * file beside it records when and how the recording started and whether it
 * finished. One recording per match: starting a new one replaces the old.
 */

export interface RecordingMeta {
  matchId: string
  startedAt: number
  mimeType: string
  /** Set when the recorder stopped normally; absent means the tab died first. */
  finishedAt?: number
  /** Size of the video saved so far. */
  bytes: number
}

type StoredMeta = Omit<RecordingMeta, 'bytes'>

/** Whether this browser can stream writes into an OPFS file. */
export function recordingStorageSupported(): boolean {
  return (
    typeof navigator !== 'undefined' &&
    typeof navigator.storage?.getDirectory === 'function' &&
    typeof FileSystemFileHandle !== 'undefined' &&
    typeof FileSystemFileHandle.prototype.createWritable === 'function'
  )
}

const videoName = (matchId: string) => `recording-${matchId}`
const metaName = (matchId: string) => `recording-${matchId}.json`

async function writeFile(handle: FileSystemFileHandle, data: Blob | string) {
  const writable = await handle.createWritable()
  await writable.write(data)
  await writable.close()
}

async function writeMeta(meta: StoredMeta) {
  const dir = await navigator.storage.getDirectory()
  await writeFile(await dir.getFileHandle(metaName(meta.matchId), { create: true }), JSON.stringify(meta))
}

export async function getRecordingMeta(matchId: string): Promise<RecordingMeta | null> {
  try {
    const dir = await navigator.storage.getDirectory()
    const stored = JSON.parse(
      await (await (await dir.getFileHandle(metaName(matchId))).getFile()).text(),
    ) as StoredMeta
    const video = await (await dir.getFileHandle(videoName(matchId))).getFile()
    return { ...stored, bytes: video.size }
  } catch {
    return null
  }
}

/** Starts a fresh recording for the match, discarding any earlier one. */
export async function beginRecording(matchId: string, mimeType: string): Promise<void> {
  await deleteRecording(matchId)
  // Ask the browser not to evict the recording under storage pressure.
  void navigator.storage.persist?.().catch(() => undefined)
  const dir = await navigator.storage.getDirectory()
  await dir.getFileHandle(videoName(matchId), { create: true })
  await writeMeta({ matchId, startedAt: Date.now(), mimeType })
}

/** Appends a chunk and returns the video's total size so far. */
export async function appendChunk(matchId: string, data: Blob): Promise<number> {
  const dir = await navigator.storage.getDirectory()
  const handle = await dir.getFileHandle(videoName(matchId))
  // Seek to the file's real end rather than a counter, so a write that landed
  // just before the tab died can't leave a gap or overlap.
  const size = (await handle.getFile()).size
  const writable = await handle.createWritable({ keepExistingData: true })
  await writable.seek(size)
  await writable.write(data)
  await writable.close()
  return size + data.size
}

export async function finishRecording(matchId: string): Promise<void> {
  const meta = await getRecordingMeta(matchId)
  if (meta) await writeMeta({ matchId, startedAt: meta.startedAt, mimeType: meta.mimeType, finishedAt: Date.now() })
}

/** The recorded file. */
export async function assembleRecording(matchId: string): Promise<Blob | null> {
  const meta = await getRecordingMeta(matchId)
  if (!meta || meta.bytes === 0) return null
  const dir = await navigator.storage.getDirectory()
  const file = await (await dir.getFileHandle(videoName(matchId))).getFile()
  return file.slice(0, file.size, meta.mimeType)
}

export async function deleteRecording(matchId: string): Promise<void> {
  const dir = await navigator.storage.getDirectory()
  for (const name of [videoName(matchId), metaName(matchId)]) {
    await dir.removeEntry(name).catch(() => undefined)
  }
}
