import { useSyncExternalStore } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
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
type FootballLiveEvent = components['schemas']['FootballLiveEvent']
type CricketLiveEvent = components['schemas']['CricketLiveEvent']
type NetballLiveEvent = components['schemas']['NetballLiveEvent']
type TennisLiveEvent = components['schemas']['TennisLiveEvent']
/** Badminton, squash and table tennis record the same point event. Only table
 *  tennis takes an opening serve. */
type RallyLiveEvent = components['schemas']['TableTennisLiveEvent']

/**
 * A match's raw live-scoring event log, in append order. Unlike the derived
 * score (`useMatchScore`), this has no size ceiling (one DynamoDB item per
 * event) and stays fully readable regardless of match length or status, so a
 * completed match's full run-progression graph reads deliveries from here
 * (see `inningsDeliveriesFromEvents`) rather than the score, which only ever
 * carries the current innings' totals plus a bounded recent-deliveries
 * window. The endpoint itself is paginated (a long match's log can run to
 * thousands of events), so this drains every page — fine for a one-shot
 * fetch on a match detail page, not meant for polling.
 */
export function useLiveEvents(matchId: string | undefined, options?: { enabled?: boolean }) {
  return useQuery({
    queryKey: ['live-events', matchId],
    enabled: !!matchId && (options?.enabled ?? true),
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
  return useAppendLiveEvent<TennisLiveEvent>(match, 'Tennis')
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
