import { dehydrate, hydrate, type DehydratedState, type Query, type QueryClient } from '@tanstack/react-query'

/** How long a finished tournament's data is used before it's fetched again.
 *  Results can still be corrected, so this stays short. */
const FINISHED_STALE_MS = 10 * 60 * 1000

/** How long it's kept, to show straight away while it's fetched again. */
export const RESULTS_KEEP_MS = 24 * 60 * 60 * 1000

/** Leaves room in `localStorage` for the offline scoring queue. */
const MAX_CHARS = 500_000

const storageKey = (account: string) => `agon-results:${account}`

/** A `staleTime` for anything belonging to a tournament or match. */
export function resultStaleTime(status: string | undefined): number {
  return status === 'completed' || status === 'cancelled' ? FINISHED_STALE_MS : 0
}

/** The queries worth keeping: for each finished tournament, newest first, all
 *  of its own queries and its matches', plus the names shown on them. */
function snapshot(client: QueryClient): string {
  const { queries } = dehydrate(client)
  const dataOf = <T>(key: unknown[]) => client.getQueryData<T>(key)
  const finished = queries
    .filter((q) => q.queryKey[0] === 'tournament' && q.queryKey.length === 2)
    .filter((q) => resultStaleTime((q.state.data as { status?: string } | undefined)?.status) > 0)
    .sort((a, b) => b.state.dataUpdatedAt - a.state.dataUpdatedAt)
  let kept = finished.length ? queries.filter((q) => q.queryKey[0] === 'entrant-display') : []
  for (const { queryKey } of finished) {
    const id = queryKey[1]
    const matches = new Set(dataOf<{ id: string }[]>(['tournament', id, 'matches'])?.map((m) => m.id))
    const next = kept.concat(
      queries.filter(
        (q) =>
          (q.queryKey[0] === 'tournament' && q.queryKey[1] === id) ||
          (q.queryKey[0] === 'match' && q.queryKey.length === 2 && matches.has(q.queryKey[1] as string)),
      ),
    )
    if (JSON.stringify(next).length > MAX_CHARS) break
    kept = next
  }
  return JSON.stringify({ mutations: [], queries: kept } satisfies DehydratedState)
}

/** Puts an account's saved results back into its new query client. */
export function restoreResults(client: QueryClient, account: string): void {
  try {
    const saved = localStorage.getItem(storageKey(account))
    if (!saved) return
    const state = JSON.parse(saved) as DehydratedState
    const oldest = Date.now() - RESULTS_KEEP_MS
    state.queries = state.queries.filter((q) => q.state.dataUpdatedAt > oldest)
    hydrate(client, state, { defaultOptions: { queries: { gcTime: RESULTS_KEEP_MS } } })
  } catch {
    // Storage unavailable or unreadable: everything is fetched as usual.
  }
}

/** Saves finished results as they change. Returns the unsubscribe. */
export function saveResults(client: QueryClient, account: string): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined
  const saved = new Set(['tournament', 'match', 'entrant-display'])
  const unsubscribe = client.getQueryCache().subscribe((event: { type: string; query: Query }) => {
    if (event.type !== 'updated' || !saved.has(event.query.queryKey[0] as string)) return
    clearTimeout(timer)
    timer = setTimeout(() => {
      try {
        localStorage.setItem(storageKey(account), snapshot(client))
      } catch {
        // Full or unavailable: nothing is saved.
      }
    }, 1000)
  })
  return () => {
    clearTimeout(timer)
    unsubscribe()
  }
}

export function clearResults(account: string): void {
  try {
    localStorage.removeItem(storageKey(account))
  } catch {
    // Storage unavailable: nothing was saved.
  }
}
