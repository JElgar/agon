/**
 * Local store for in-progress match recordings. Every chunk the
 * `MediaRecorder` emits is saved as it arrives, so a tab the OS kills
 * mid-match loses at most the last few seconds rather than the whole video.
 * One recording per match: starting a new one replaces the old.
 *
 * The video bytes go to one append-only file per recording in the origin
 * private file system (OPFS), which is built for large files and avoids
 * holding hours of video as database blobs. Browsers that can't stream
 * writes to OPFS (older Safari) fall back to IndexedDB chunk rows. Small
 * bookkeeping about each recording always lives in IndexedDB.
 */

const DB_NAME = 'agon-recordings'
const DB_VERSION = 1
const CHUNKS = 'chunks'
const META = 'meta'

export interface RecordingMeta {
  matchId: string
  startedAt: number
  mimeType: string
  /** Set when the recorder stopped normally; absent means the tab died first. */
  finishedAt?: number
  /** Last time a chunk was safely stored. */
  lastChunkAt?: number
  chunkCount: number
  bytes: number
  /** Where the video bytes live. */
  storage: 'opfs' | 'idb'
}

function recordingFileName(matchId: string): string {
  return `recording-${matchId}`
}

/** Whether this browser can append to an OPFS file from the main thread. */
async function opfsAppendable(): Promise<boolean> {
  try {
    if (!navigator.storage?.getDirectory) return false
    const dir = await navigator.storage.getDirectory()
    const handle = await dir.getFileHandle('recording-probe', { create: true })
    if (typeof handle.createWritable !== 'function') return false
    const writable = await handle.createWritable()
    await writable.write(new Blob(['x']))
    await writable.close()
    await dir.removeEntry('recording-probe')
    return true
  } catch {
    return false
  }
}

async function appendToOpfsFile(matchId: string, data: Blob): Promise<void> {
  const dir = await navigator.storage.getDirectory()
  const handle = await dir.getFileHandle(recordingFileName(matchId))
  // Seek to the file's real end rather than a counter, so a write that landed
  // just before the tab died can't leave a gap or overlap.
  const size = (await handle.getFile()).size
  const writable = await handle.createWritable({ keepExistingData: true })
  await writable.seek(size)
  await writable.write(data)
  await writable.close()
}

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DB_NAME, DB_VERSION)
    request.onupgradeneeded = () => {
      const db = request.result
      db.createObjectStore(CHUNKS, { keyPath: ['matchId', 'seq'] })
      db.createObjectStore(META, { keyPath: 'matchId' })
    }
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
}

function done(transaction: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    transaction.oncomplete = () => resolve()
    transaction.onerror = () => reject(transaction.error)
    transaction.onabort = () => reject(transaction.error)
  })
}

function result<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
}

export async function getRecordingMeta(matchId: string): Promise<RecordingMeta | null> {
  const db = await openDb()
  try {
    const meta = await result(db.transaction(META).objectStore(META).get(matchId))
    return (meta as RecordingMeta | undefined) ?? null
  } finally {
    db.close()
  }
}

/** Starts a fresh recording for the match, discarding any earlier one. */
export async function beginRecording(matchId: string, mimeType: string): Promise<RecordingMeta> {
  await deleteRecording(matchId)
  // Ask the browser not to evict the recording under storage pressure.
  void navigator.storage?.persist?.().catch(() => undefined)
  const useOpfs = await opfsAppendable()
  if (useOpfs) {
    const dir = await navigator.storage.getDirectory()
    await dir.getFileHandle(recordingFileName(matchId), { create: true })
  }
  const meta: RecordingMeta = {
    matchId,
    startedAt: Date.now(),
    mimeType,
    chunkCount: 0,
    bytes: 0,
    storage: useOpfs ? 'opfs' : 'idb',
  }
  const db = await openDb()
  try {
    const t = db.transaction(META, 'readwrite')
    t.objectStore(META).put(meta)
    await done(t)
  } finally {
    db.close()
  }
  return meta
}

/** Appends a chunk and updates the totals. */
export async function appendChunk(matchId: string, data: Blob): Promise<RecordingMeta> {
  const meta = await getRecordingMeta(matchId)
  if (!meta) throw new Error('No recording in progress for this match')
  const next: RecordingMeta = {
    ...meta,
    chunkCount: meta.chunkCount + 1,
    bytes: meta.bytes + data.size,
    lastChunkAt: Date.now(),
  }
  // The file write must finish before the IndexedDB transaction opens: a
  // transaction commits on its own as soon as it has nothing pending.
  if (meta.storage === 'opfs') await appendToOpfsFile(matchId, data)
  const db = await openDb()
  try {
    const t = db.transaction([CHUNKS, META], 'readwrite')
    if (meta.storage === 'idb') t.objectStore(CHUNKS).put({ matchId, seq: meta.chunkCount, data })
    t.objectStore(META).put(next)
    await done(t)
    return next
  } finally {
    db.close()
  }
}

export async function finishRecording(matchId: string): Promise<RecordingMeta | null> {
  const db = await openDb()
  try {
    const t = db.transaction(META, 'readwrite')
    const store = t.objectStore(META)
    const meta = (await result(store.get(matchId))) as RecordingMeta | undefined
    if (!meta) return null
    const next = { ...meta, finishedAt: Date.now() }
    store.put(next)
    await done(t)
    return next
  } finally {
    db.close()
  }
}

/** The recorded file: the OPFS file itself, or every stored chunk joined in order. */
export async function assembleRecording(matchId: string): Promise<Blob | null> {
  const meta = await getRecordingMeta(matchId)
  if (!meta || meta.chunkCount === 0) return null
  if (meta.storage === 'opfs') {
    const dir = await navigator.storage.getDirectory()
    const file = await (await dir.getFileHandle(recordingFileName(matchId))).getFile()
    return file.slice(0, file.size, meta.mimeType)
  }
  const db = await openDb()
  try {
    const range = IDBKeyRange.bound([matchId, 0], [matchId, Number.MAX_SAFE_INTEGER])
    const rows = (await result(db.transaction(CHUNKS).objectStore(CHUNKS).getAll(range))) as {
      data: Blob
    }[]
    return new Blob(
      rows.map((r) => r.data),
      { type: meta.mimeType },
    )
  } finally {
    db.close()
  }
}

export async function deleteRecording(matchId: string): Promise<void> {
  try {
    const dir = await navigator.storage.getDirectory()
    await dir.removeEntry(recordingFileName(matchId))
  } catch {
    // No OPFS file, or no OPFS at all.
  }
  const db = await openDb()
  try {
    const t = db.transaction([CHUNKS, META], 'readwrite')
    t.objectStore(CHUNKS).delete(IDBKeyRange.bound([matchId, 0], [matchId, Number.MAX_SAFE_INTEGER]))
    t.objectStore(META).delete(matchId)
    await done(t)
  } finally {
    db.close()
  }
}
