import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'

type LiveEvent = components['schemas']['LiveEvent']
type LiveScoreSnapshot = components['schemas']['LiveScoreSnapshot']

/** Drains every page of a match's raw live event log, oldest first. */
export async function fetchLiveEvents(matchId: string): Promise<LiveEvent[]> {
  const events: LiveEvent[] = []
  let cursor: string | undefined
  for (;;) {
    const { data, response } = await fetchClient.GET('/matches/{match_id}/live/events', {
      params: { path: { match_id: matchId }, query: { cursor, limit: 50 } },
    })
    if (response.status === 404) return []
    if (!data) throw new Error('Failed to load live events')
    events.push(...data.items)
    if (!data.next_cursor) break
    cursor = data.next_cursor
  }
  return events
}

/**
 * The match's `live_seq` counter: the `expected_last_seq` of the next append.
 *
 * Not the same as the log's highest `seq`. The counter also goes up when an
 * event is undone, which leaves no event at the new number, so appending at
 * the log's highest `seq` after an undo is always a conflict.
 */
export async function fetchLiveSeq(matchId: string): Promise<number> {
  const { data, response } = await fetchClient.GET('/matches/{match_id}/live/seq', {
    params: { path: { match_id: matchId } },
  })
  if (response.status === 404) return 0
  if (!data) throw new Error('Failed to load live seq')
  return data.last_seq
}

/** The server won't undo this event. */
export class UndoRefusedError extends Error {}

/** Undoes the event at `seq`, which must be the last one in the log. */
export async function deleteLiveEvent(matchId: string, seq: number): Promise<LiveScoreSnapshot> {
  const { data, response } = await fetchClient.DELETE('/matches/{match_id}/live/events/{seq}', {
    params: { path: { match_id: matchId, seq } },
  })
  if (data) return data
  if (response.status === 400) {
    throw new UndoRefusedError('Only the most recently recorded event can be undone')
  }
  if (response.status === 403 || response.status === 404) {
    throw new UndoRefusedError('Failed to undo that event')
  }
  throw new Error('Failed to undo that event')
}

export function undoTargetSeqQueryKey(matchId: string | undefined) {
  return ['live-undo-target-seq', matchId] as const
}
