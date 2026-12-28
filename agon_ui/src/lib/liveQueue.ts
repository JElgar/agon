/**
 * The offline queue behind live scoring. An event is saved on the device
 * first and uploaded after, so scoring carries on without a connection and
 * survives a reload.
 *
 * Each match has one `LiveRecord` in `localStorage`: the last score the server
 * gave, plus the events it hasn't confirmed. The score on screen is that score
 * with those events applied by `agon_core`, the code the server uses too.
 *
 * An upload that gets no answer may still have been recorded. Its events stay
 * marked `sent`, and are looked up in the server's log by who recorded them and
 * when, before anything else is sent, so none is lost or recorded twice.
 */
import type { QueryClient } from '@tanstack/react-query'
import { currentUserQuery } from '@/hooks/useCurrentUser'
import { applyLiveEvents } from '@/lib/agonCore'
import { fetchClient } from '@/lib/api-client'
import { auth } from '@/lib/auth'
import {
  UndoRefusedError,
  deleteLiveEvent,
  fetchLiveEvents,
  fetchLiveSeq,
  undoTargetSeqQueryKey,
} from '@/lib/liveEvents'
import { matchScoreQueryKey } from '@/lib/matchScore'
import type { components } from '@/types/api'

type Match = components['schemas']['Match']
type Score = components['schemas']['Score']
type CurrentUser = components['schemas']['User'] | null
export type LiveEventInput = components['schemas']['LiveEventInput']

interface QueuedEvent {
  /** To the millisecond, as the server keeps it. No two events in the queue
   *  share one, so it also tells them apart. */
  occurredAt: string
  event: LiveEventInput
  /** An upload was attempted, so the server may already have it. */
  sent: boolean
  /** Undone after an upload was attempted: if the server has it, delete it. */
  undone: boolean
}

export interface LiveRecord {
  match: Match
  /** The last score the server gave, without `events`. */
  base: Score | null
  /** The log position to append at. Null when it has to be asked for. */
  baseSeq: number | null
  /** `base` with `events` applied: the score to show. */
  view: Score | null
  events: QueuedEvent[]
  /** Why the server refused the events. Uploading stops until the scorer
   *  retries or discards them. */
  error: string | null
  savedAt: number
}

/** Whose queue it is, and the query cache its results go into. */
export interface LiveContext {
  /** The signed-in account's id. */
  account: string
  queryClient: QueryClient
}

/** The server caps a batch at `MAX_LIVE_EVENTS_PER_BATCH`. */
const MAX_BATCH = 98
const MAX_CONFLICTS = 5
const RETRY_BASE_MS = 2_000
const RETRY_MAX_MS = 30_000
/** How long a record with nothing left to upload is kept. */
const KEEP_MS = 7 * 24 * 60 * 60 * 1000

const PREFIX = 'agon:live-scoring:'
const storageKey = (account: string, matchId: string) => `${PREFIX}${account}:${matchId}`

// ---------------------------------------------------------------------------
// Storage
// ---------------------------------------------------------------------------

/** Parsed records by the string they came from, so an unchanged record keeps
 *  its identity between reads. */
const parsed = new Map<string, { raw: string; record: LiveRecord }>()
const listeners = new Set<() => void>()

function notify() {
  listeners.forEach((listener) => listener())
}

export function subscribeLiveRecords(listener: () => void): () => void {
  const onStorage = (e: StorageEvent) => {
    if (e.key === null || e.key.startsWith(PREFIX)) listener()
  }
  listeners.add(listener)
  window.addEventListener('storage', onStorage)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', onStorage)
  }
}

export function readLiveRecord(account: string, matchId: string): LiveRecord | null {
  const key = storageKey(account, matchId)
  let raw: string | null = null
  try {
    raw = localStorage.getItem(key)
  } catch {
    // Storage disabled: nothing was saved.
  }
  if (!raw) return null
  const known = parsed.get(key)
  if (known?.raw === raw) return known.record
  try {
    const record = JSON.parse(raw) as LiveRecord
    parsed.set(key, { raw, record })
    return record
  } catch {
    return null
  }
}

function writeLiveRecord(account: string, record: LiveRecord) {
  const key = storageKey(account, record.match.id)
  const raw = JSON.stringify({ ...record, savedAt: Date.now() })
  localStorage.setItem(key, raw)
  notify()
}

function updateLiveRecord(
  account: string,
  matchId: string,
  change: (record: LiveRecord) => LiveRecord,
): void {
  const record = readLiveRecord(account, matchId)
  if (!record) return
  const next = change(record)
  if (next !== record) writeLiveRecord(account, next)
}

function removeLiveRecord(account: string, matchId: string) {
  const key = storageKey(account, matchId)
  try {
    localStorage.removeItem(key)
  } catch {
    // Storage disabled: there is nothing to remove.
  }
  parsed.delete(key)
  notify()
}

/** The ids of every match this account has a record for. */
function savedMatchIds(account: string): string[] {
  const prefix = storageKey(account, '')
  try {
    return Object.keys(localStorage)
      .filter((key) => key.startsWith(prefix))
      .map((key) => key.slice(prefix.length))
  } catch {
    return []
  }
}

// ---------------------------------------------------------------------------
// Recording
// ---------------------------------------------------------------------------

/** Keeps what the scoring screen needs to open without a connection. Does
 *  nothing while events are queued, whose record already has it. */
export function rememberMatch(ctx: LiveContext, match: Match, score: Score | null | undefined) {
  const record = readLiveRecord(ctx.account, match.id)
  if (record?.events.length) return
  const base = score === undefined ? (record?.base ?? null) : score
  try {
    writeLiveRecord(ctx.account, {
      match,
      base,
      baseSeq: record?.baseSeq ?? null,
      view: base,
      events: [],
      error: null,
      savedAt: 0,
    })
  } catch {
    // No room or no storage: scoring this match needs a connection.
  }
}

/** The time now, or just after the last queued event if that isn't later. */
function nextOccurredAt(events: QueuedEvent[]): string {
  const last = events.at(-1)
  return new Date(Math.max(Date.now(), last ? Date.parse(last.occurredAt) + 1 : 0)).toISOString()
}

/** Records an event: saves it, shows it in the score, and starts uploading. */
export async function recordLiveEvent(ctx: LiveContext, match: Match, event: LiveEventInput) {
  const scoreKey = matchScoreQueryKey(match.id)
  // An answer still on its way predates this event.
  await ctx.queryClient.cancelQueries({ queryKey: scoreKey })
  const record = readLiveRecord(ctx.account, match.id)
  const events = record?.events ?? []
  const shown = ctx.queryClient.getQueryData<Score | null>(scoreKey)
  try {
    writeLiveRecord(ctx.account, {
      match,
      base: events.length || shown === undefined ? (record?.base ?? null) : shown,
      baseSeq: record?.baseSeq ?? null,
      view: record?.view ?? null,
      events: [
        ...events,
        {
          occurredAt: nextOccurredAt(events),
          event,
          sent: false,
          undone: false,
        },
      ],
      error: record?.error ?? null,
      savedAt: 0,
    })
  } catch {
    throw new Error("Couldn't save that event: this device has no storage left")
  }
  await showScore(ctx, match.id)
  uploadInBackground(ctx, match.id)
}

/** Undoes the last queued event. False when none is queued, so the last event
 *  is one the server has. */
export async function undoQueuedEvent(ctx: LiveContext, matchId: string): Promise<boolean> {
  const last = readLiveRecord(ctx.account, matchId)?.events.filter((e) => !e.undone).at(-1)
  if (!last) return false
  updateLiveRecord(ctx.account, matchId, (record) => ({
    ...record,
    events: last.sent
      ? record.events.map((e) => (e.occurredAt === last.occurredAt ? { ...e, undone: true } : e))
      : record.events.filter((e) => e.occurredAt !== last.occurredAt),
  }))
  await showScore(ctx, matchId)
  uploadInBackground(ctx, matchId)
  return true
}

/** Undoes the last event the server has. */
export async function undoServerEvent(ctx: LiveContext, matchId: string, seq: number) {
  const data = await deleteLiveEvent(matchId, seq)
  updateLiveRecord(ctx.account, matchId, (record) => ({
    ...record,
    base: data.score,
    baseSeq: data.last_seq,
  }))
  await showScore(ctx, matchId, data.score)
  void ctx.queryClient.invalidateQueries({ queryKey: undoTargetSeqQueryKey(matchId) })
  refreshMatch(ctx, matchId)
}

/** Lets a refused upload be tried again. */
export function retryUpload(ctx: LiveContext, matchId: string) {
  updateLiveRecord(ctx.account, matchId, (record) => ({ ...record, error: null }))
  uploadInBackground(ctx, matchId)
}

/** Drops every queued event and goes back to the server's score. */
export async function discardQueue(ctx: LiveContext, matchId: string) {
  removeLiveRecord(ctx.account, matchId)
  await ctx.queryClient.invalidateQueries({ queryKey: matchScoreQueryKey(matchId) })
  void ctx.queryClient.invalidateQueries({ queryKey: undoTargetSeqQueryKey(matchId) })
}

/** Works out the score to show from the record, and shows it. */
async function showScore(ctx: LiveContext, matchId: string, withoutRecord?: Score) {
  for (;;) {
    const record = readLiveRecord(ctx.account, matchId)
    if (!record) {
      if (withoutRecord) ctx.queryClient.setQueryData(matchScoreQueryKey(matchId), withoutRecord)
      return
    }
    const events = record.events
      .filter((e) => !e.undone)
      .map((e) => ({ occurred_at: e.occurredAt, event: e.event }))
    // Without the scoring code (not downloaded yet, and now offline) the event
    // is still saved, and the server's answer brings the score up to date.
    const view = await applyLiveEvents(record.match, record.base, events).catch(() => record.view)
    // Another event may have been recorded meanwhile.
    if (readLiveRecord(ctx.account, matchId) !== record) continue
    writeLiveRecord(ctx.account, { ...record, view })
    await ctx.queryClient.cancelQueries({ queryKey: matchScoreQueryKey(matchId) })
    const latest = readLiveRecord(ctx.account, matchId)
    ctx.queryClient.setQueryData(matchScoreQueryKey(matchId), latest?.view ?? view)
    return
  }
}

function refreshMatch(ctx: LiveContext, matchId: string) {
  // The first event starts the match, and undoing it un-starts it.
  void ctx.queryClient.invalidateQueries({ queryKey: ['match', matchId] })
  void ctx.queryClient.invalidateQueries({ queryKey: ['feed'] })
}

// ---------------------------------------------------------------------------
// Uploading
// ---------------------------------------------------------------------------

/** The server refused the events, so sending them again won't help. */
class RefusedError extends Error {}

const uploads = new Map<string, Promise<void>>()
const retries = new Map<string, { failures: number; timer: ReturnType<typeof setTimeout> }>()

/** Whether the last upload failed and is waiting to be tried again. */
export function isUploadWaiting(account: string, matchId: string): boolean {
  return retries.has(storageKey(account, matchId))
}

/** Uploads every queued event. Rejects if any is still queued afterwards. */
export function uploadQueue(ctx: LiveContext, matchId: string): Promise<void> {
  const key = storageKey(ctx.account, matchId)
  const running = uploads.get(key)
  if (running) return running
  const upload = withLock(key, () => uploadAll(ctx, matchId))
    .then(
      () => {
        clearTimeout(retries.get(key)?.timer)
        retries.delete(key)
      },
      (error: unknown) => {
        const failures = (retries.get(key)?.failures ?? 0) + 1
        clearTimeout(retries.get(key)?.timer)
        retries.delete(key)
        if (!(error instanceof RefusedError)) {
          const delay = Math.min(RETRY_BASE_MS * 2 ** (failures - 1), RETRY_MAX_MS)
          const timer = setTimeout(() => uploadInBackground(ctx, matchId), delay)
          retries.set(key, { failures, timer })
        }
        throw error
      },
    )
    .finally(() => {
      uploads.delete(key)
      notify()
    })
  uploads.set(key, upload)
  return upload
}

function uploadInBackground(ctx: LiveContext, matchId: string) {
  uploadQueue(ctx, matchId).catch(() => {
    // Already scheduled to run again, or shown to the scorer.
  })
}

/** Uploads whatever is queued now and whenever the connection or the app comes
 *  back. Returns a function that stops it. */
export function startLiveUploads(ctx: LiveContext): () => void {
  const uploadPending = () => {
    for (const matchId of savedMatchIds(ctx.account)) {
      const record = readLiveRecord(ctx.account, matchId)
      if (record?.events.length) uploadInBackground(ctx, matchId)
      else if (!record || Date.now() - record.savedAt > KEEP_MS) removeLiveRecord(ctx.account, matchId)
    }
  }
  const onVisible = () => {
    if (document.visibilityState === 'visible') uploadPending()
  }
  uploadPending()
  window.addEventListener('online', uploadPending)
  document.addEventListener('visibilitychange', onVisible)
  return () => {
    window.removeEventListener('online', uploadPending)
    document.removeEventListener('visibilitychange', onVisible)
    for (const [key, { timer }] of retries) {
      if (!key.startsWith(storageKey(ctx.account, ''))) continue
      clearTimeout(timer)
      retries.delete(key)
    }
  }
}

/** One tab uploads at a time. */
function withLock(name: string, run: () => Promise<void>): Promise<void> {
  return 'locks' in navigator ? navigator.locks.request(name, run) : run()
}

async function uploadAll(ctx: LiveContext, matchId: string) {
  let conflicts = 0
  for (;;) {
    const record = readLiveRecord(ctx.account, matchId)
    if (!record?.events.length) return
    if (record.error) throw new RefusedError(record.error)
    if ((await auth.getSession())?.user.id !== ctx.account) throw new Error('Signed out')

    if (record.events.some((e) => e.sent)) {
      await settleSentEvents(ctx, matchId)
    } else if (!(await sendBatch(ctx, matchId)) && ++conflicts >= MAX_CONFLICTS) {
      throw new Error('Someone else is scoring this match')
    }
  }
}

/** Sends the next batch. False if the log had moved on, which leaves the batch
 *  marked `sent` for `settleSentEvents` to sort out. */
async function sendBatch(ctx: LiveContext, matchId: string): Promise<boolean> {
  const expected = readLiveRecord(ctx.account, matchId)?.baseSeq ?? (await fetchLiveSeq(matchId))
  // Read after that request: an event can be undone while it runs.
  const batch = readLiveRecord(ctx.account, matchId)?.events.slice(0, MAX_BATCH) ?? []
  if (!batch.length) return true
  const inBatch = new Set(batch.map((e) => e.occurredAt))
  const markSent = (sent: boolean) => (e: QueuedEvent) => (inBatch.has(e.occurredAt) ? { ...e, sent } : e)
  updateLiveRecord(ctx.account, matchId, (record) => ({
    ...record,
    events: record.events.map(markSent(true)),
  }))

  const { data, error, response } = await fetchClient.POST('/matches/{match_id}/live/events', {
    params: { path: { match_id: matchId } },
    body: {
      expected_last_seq: expected,
      events: batch.map((e) => ({ occurred_at: e.occurredAt, event: e.event })),
    },
  })

  if (data) {
    updateLiveRecord(ctx.account, matchId, (record) => {
      // The new score includes an event undone while it was uploading. Leave
      // the batch for `settleSentEvents`, which deletes that event first.
      if (record.events.some((e) => e.undone && inBatch.has(e.occurredAt))) return record
      return {
        ...record,
        base: data.score,
        baseSeq: data.last_seq,
        events: record.events.filter((e) => !inBatch.has(e.occurredAt)),
      }
    })
    ctx.queryClient.setQueryData(undoTargetSeqQueryKey(matchId), data.last_seq)
    await showScore(ctx, matchId)
    refreshMatch(ctx, matchId)
    return true
  }
  if (response.status === 409) {
    updateLiveRecord(ctx.account, matchId, (record) => ({ ...record, baseSeq: null }))
    return false
  }
  if ([400, 403, 404].includes(response.status)) {
    const message = (error as { message?: string } | undefined)?.message ?? 'the server refused them'
    updateLiveRecord(ctx.account, matchId, (record) => ({
      ...record,
      error: message,
      events: record.events.filter((e) => !(e.undone && inBatch.has(e.occurredAt))).map(markSent(false)),
    }))
    throw new RefusedError(message)
  }
  throw new Error(`Failed to upload live events (${response.status})`)
}

/** Finds out which `sent` events the server recorded, deletes the ones undone
 *  since, and puts the rest back in the queue. */
async function settleSentEvents(ctx: LiveContext, matchId: string) {
  const log = await fetchLiveEvents(matchId)
  const me =
    ctx.queryClient.getQueryData<CurrentUser>(currentUserQuery.queryKey) ??
    (await ctx.queryClient.fetchQuery(currentUserQuery))
  if (!me) throw new Error('Failed to load the signed-in user')
  const seqs = new Map(
    log
      .filter((e) => e.recorded_by_user_id === me.profile.id)
      .map((e) => [new Date(e.occurred_at).toISOString(), e.seq] as const),
  )

  // Newest first: the server only deletes the end of the log.
  const undone = (readLiveRecord(ctx.account, matchId)?.events ?? [])
    .filter((e) => e.undone && seqs.has(e.occurredAt))
    .reverse()
  for (const e of undone) {
    try {
      await deleteLiveEvent(matchId, seqs.get(e.occurredAt)!)
    } catch (error) {
      // Another device recorded something after it, so it stays in the score.
      if (!(error instanceof UndoRefusedError)) throw error
    }
  }

  const seq = await fetchLiveSeq(matchId)
  const { data, response } = await fetchClient.GET('/matches/{match_id}/score', {
    params: { path: { match_id: matchId } },
  })
  if (!data && response.status !== 404) throw new Error('Failed to load score')

  const handled = new Set(undone.map((e) => e.occurredAt))
  updateLiveRecord(ctx.account, matchId, (record) => {
    // `data` still includes an event undone since the deletes above. Go round
    // again rather than show it.
    const missed = (e: QueuedEvent) => e.undone && seqs.has(e.occurredAt) && !handled.has(e.occurredAt)
    if (record.events.some(missed)) return record
    return {
      ...record,
      base: data ?? null,
      baseSeq: seq,
      events: record.events
        .filter((e) => !e.sent || !(seqs.has(e.occurredAt) || e.undone))
        .map((e) => ({ ...e, sent: false })),
    }
  })
  await showScore(ctx, matchId)
  void ctx.queryClient.invalidateQueries({ queryKey: undoTargetSeqQueryKey(matchId) })
  refreshMatch(ctx, matchId)
}
