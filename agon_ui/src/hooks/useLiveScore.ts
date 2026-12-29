import { useMemo, useSyncExternalStore } from 'react'
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { scoreAfterEach } from '@/lib/agonCore'
import { pointsByGame, type TimelineGame } from '@/lib/pointsTimeline'
import type { RallySport } from '@/lib/rallyScore'
import type { components } from '@/types/api'
import { useAuth } from '@/hooks/useAuth'
import { fetchLiveEvents, undoTargetSeqQueryKey } from '@/lib/liveEvents'
import {
  isUploadWaiting,
  readLiveRecord,
  recordLiveEvent,
  subscribeLiveRecords,
  undoQueuedEvent,
  undoServerEvent,
  uploadQueue,
  type LiveContext,
  type LiveEventInput,
  type LiveRecord,
} from '@/lib/liveQueue'

type Match = components['schemas']['Match']
type Score = components['schemas']['Score']
type FootballLiveEvent = components['schemas']['FootballLiveEvent']
type CricketLiveEvent = components['schemas']['CricketLiveEvent']
type NetballLiveEvent = components['schemas']['NetballLiveEvent']
type TennisLiveEvent = components['schemas']['TennisLiveEvent']
/** Badminton, squash and table tennis record the same events. */
type RallyLiveEvent = components['schemas']['BadmintonLiveEvent']

/**
 * A match's raw live-scoring event log, in append order. Unlike the derived
 * score (`useMatchScore`), this has no size ceiling (one DynamoDB item per
 * event) and stays fully readable regardless of match length or status, so a
 * completed match's full run-progression graph reads deliveries from here
 * (see `inningsDeliveriesFromEvents`) rather than the score, which only ever
 * carries the current innings' totals plus a bounded recent-deliveries
 * window. The endpoint itself is paginated (a long match's log can run to
 * thousands of events), so this drains every page — fine for a one-shot
 * fetch on a match detail page, not meant for polling. Pass what the log
 * should keep up with as `version`, such as a live score: it is read again
 * when that changes, showing the previous events meanwhile.
 */
export function useLiveEvents(matchId: string | undefined, options?: { enabled?: boolean; version?: unknown }) {
  return useQuery({
    queryKey: ['live-events', matchId, options?.version ?? null],
    enabled: !!matchId && (options?.enabled ?? true),
    placeholderData: keepPreviousData,
    queryFn: () => fetchLiveEvents(matchId!),
  })
}

/** Whose live queue the signed-in scorer's events go into. */
export function useLiveContext(): LiveContext {
  const { user } = useAuth()
  const queryClient = useQueryClient()
  return { account: user.id, queryClient }
}

/** This device's saved scoring for a match: its queued events, and whether
 *  their last upload failed. */
export function useLiveQueue(matchId: string | undefined): {
  record: LiveRecord | null
  waiting: boolean
} {
  const { account } = useLiveContext()
  const record = useSyncExternalStore(subscribeLiveRecords, () =>
    matchId ? readLiveRecord(account, matchId) : null,
  )
  const waiting = useSyncExternalStore(subscribeLiveRecords, () =>
    matchId ? isUploadWaiting(account, matchId) : false,
  )
  return { record, waiting }
}

/**
 * Every point of a racket sport's match, grouped by game: the server's log,
 * plus what this device hasn't uploaded. `score` is the live score while the
 * match is in progress. `games` is undefined until the log has loaded, and
 * empty for a match that wasn't scored live.
 */
export function usePointsTimeline(
  match: Match,
  { enabled, score }: { enabled: boolean; score?: Score | null },
): { games: TimelineGame[] | undefined; failed: boolean } {
  const { record } = useLiveQueue(match.id)
  const log = useLiveEvents(match.id, { enabled, version: score ? [score, record?.baseSeq] : undefined })
  const events = useMemo(() => {
    if (!log.data) return undefined
    const queued = record?.events ?? []
    const undone = new Set(queued.filter((e) => e.undone).map((e) => e.occurredAt))
    const recordedAt = (e: { occurred_at: string }) => new Date(e.occurred_at).toISOString()
    const uploaded = new Set(log.data.map(recordedAt))
    return [
      ...log.data.filter((e) => !undone.has(recordedAt(e))),
      ...queued
        .filter((e) => !e.undone && !uploaded.has(e.occurredAt))
        .map((e) => ({ occurred_at: e.occurredAt, event: e.event })),
    ].map(({ occurred_at, event }) => ({ occurred_at, event }))
  }, [log.data, record])
  const timeline = useQuery({
    queryKey: ['points-timeline', match.id, match.format, events],
    enabled: enabled && !!events,
    networkMode: 'always',
    placeholderData: keepPreviousData,
    queryFn: async () => pointsByGame(match, events!, await scoreAfterEach(match, events!)),
  })
  return { games: timeline.data, failed: log.isError || timeline.isError }
}

async function fetchLogTip(matchId: string): Promise<number> {
  const events = await fetchLiveEvents(matchId)
  return events.reduce((max, e) => Math.max(max, e.seq), 0)
}

/**
 * The `seq` of the last event the server has, which is the one to undo when
 * nothing is queued on this device. 0 before anything is recorded.
 */
export function useUndoTargetSeq(matchId: string | undefined) {
  return useQuery({
    queryKey: undoTargetSeqQueryKey(matchId),
    enabled: !!matchId,
    staleTime: Infinity,
    queryFn: () => fetchLogTip(matchId!),
  })
}

/**
 * Records one sport-tagged live event. It succeeds once the event is saved on
 * this device and in the score on screen; uploading carries on in the
 * background (see `lib/liveQueue`). Shared by the per-sport wrappers below.
 */
function useAppendLiveEvent<T extends { kind: string }>(match: Match, sport: LiveEventInput['sport']) {
  const ctx = useLiveContext()
  return useMutation({
    networkMode: 'always',
    mutationFn: (event: T) => recordLiveEvent(ctx, match, { sport, ...event } as unknown as LiveEventInput),
  })
}

export function useAppendFootballEvent(match: Match) {
  return useAppendLiveEvent<FootballLiveEvent>(match, 'Football')
}

export function useAppendCricketEvent(match: Match) {
  return useAppendLiveEvent<CricketLiveEvent>(match, 'Cricket')
}

export function useAppendNetballEvent(match: Match) {
  return useAppendLiveEvent<NetballLiveEvent>(match, 'Netball')
}

export function useAppendTennisEvent(match: Match) {
  // Padel's events are tennis's.
  return useAppendLiveEvent<TennisLiveEvent>(match, match.match_type === 'padel' ? 'Padel' : 'Tennis')
}

export function useAppendRallyEvent(match: Match, sport: RallySport) {
  return useAppendLiveEvent<RallyLiveEvent>(match, sport)
}

/**
 * Undoes the last recorded event. A queued one is dropped on this device, so
 * that works offline. Otherwise the server deletes `seq`, which must be the
 * last event in its log: callers pass the one they were shown, so a stale
 * button is an error rather than undoing something else.
 */
export function useUndoLastLiveEvent(matchId: string) {
  const ctx = useLiveContext()
  return useMutation({
    networkMode: 'always',
    mutationFn: async (seq: number | undefined) => {
      if (await undoQueuedEvent(ctx, matchId)) return
      if (!navigator.onLine) {
        throw new Error("That event has already been uploaded, so you'll need a connection to undo it")
      }
      // An earlier undo that hasn't reached the server comes first, and moves
      // the end of the log.
      if (readLiveRecord(ctx.account, matchId)?.events.length) {
        await uploadQueue(ctx, matchId)
        seq = await fetchLogTip(matchId)
      }
      if (seq) await undoServerEvent(ctx, matchId, seq)
    },
  })
}
