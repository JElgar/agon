/**
 * IndexedDB store for in-progress match recordings. Every chunk the
 * `MediaRecorder` emits is written here as it arrives, so a tab the OS kills
 * mid-match loses at most the last few seconds rather than the whole video.
 * One recording per match: starting a new one replaces the old.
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
  const meta: RecordingMeta = { matchId, startedAt: Date.now(), mimeType, chunkCount: 0, bytes: 0 }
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

/** Appends a chunk and updates the totals in one transaction. */
export async function appendChunk(matchId: string, data: Blob): Promise<RecordingMeta> {
  const db = await openDb()
  try {
    const t = db.transaction([CHUNKS, META], 'readwrite')
    const metaStore = t.objectStore(META)
    const meta = (await result(metaStore.get(matchId))) as RecordingMeta | undefined
    if (!meta) throw new Error('No recording in progress for this match')
    const next: RecordingMeta = {
      ...meta,
      chunkCount: meta.chunkCount + 1,
      bytes: meta.bytes + data.size,
      lastChunkAt: Date.now(),
    }
    t.objectStore(CHUNKS).put({ matchId, seq: meta.chunkCount, data })
    metaStore.put(next)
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

/** Joins every stored chunk, in order, into the recorded file. */
export async function assembleRecording(matchId: string): Promise<Blob | null> {
  const db = await openDb()
  try {
    const meta = (await result(db.transaction(META).objectStore(META).get(matchId))) as
      | RecordingMeta
      | undefined
    if (!meta || meta.chunkCount === 0) return null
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
