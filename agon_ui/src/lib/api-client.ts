import createFetchClient from 'openapi-fetch'
import createClient from 'openapi-react-query'
import type { components, paths } from '@/types/api'
import { apiRequest } from '@/wasm/agon_core/agon_core_wasm'
import { loadAgonCore } from './agonCore'
import { auth } from './auth'

type Reply = { status: number; body?: string | null; content_type: string }

// Keep the existing typed query keys and hook API. Returning a Response from
// onRequest prevents openapi-fetch from issuing a second HTTP request.
async function execute(method: string, path: string, input: unknown, signal?: AbortSignal, sessionToken?: string) {
  await loadAgonCore()
  const token = sessionToken ?? (await auth.getSession())?.access_token
  signal?.throwIfAborted()
  const reply: Reply = JSON.parse(await apiRequest(
    new URL('/api', window.location.origin).href,
    token,
    method,
    path,
    JSON.stringify(input),
    signal,
  ))
  signal?.throwIfAborted()
  const headers = new Headers()
  if (reply.content_type) headers.set('Content-Type', reply.content_type)
  if (reply.body == null) headers.set('Content-Length', '0')
  return new Response(reply.body ?? null, { status: reply.status, headers })
}

const fetchClient = createFetchClient<paths>({ baseUrl: '/api' })
fetchClient.use({
  async onRequest({ request, schemaPath, params }) {
    const body = request.body ? await request.json() : undefined
    return execute(request.method, schemaPath, { ...params, body }, request.signal)
  },
})

type Models = components['schemas']

// A push token belongs to the session that started registration.
export function registerDevice(body: Models['RegisterDeviceInput'], token: string) {
  return execute('POST', '/devices', { body }, undefined, token)
}

export const live = {
  async events(matchId: string, signal?: AbortSignal): Promise<Models['LiveEvent'][]> {
    const response = await execute('LIVE', 'events', { match_id: matchId }, signal)
    if (response.status === 404) return []
    if (!response.ok) throw new Error('Failed to load live events')
    return response.json()
  },
  async undoTarget(matchId: string, signal?: AbortSignal): Promise<number> {
    const response = await execute('LIVE', 'undoTarget', { match_id: matchId }, signal)
    if (response.status === 404) return 0
    if (!response.ok) throw new Error('Failed to load undo target')
    return response.json()
  },
  async record(matchId: string, expected: number, event: Models['NewLiveEventInput']): Promise<Models['LiveScoreSnapshot']> {
    const response = await execute('LIVE', 'record', {
      match_id: matchId, expected_last_seq: expected, event,
    })
    if (!response.ok) throw new Error('Failed to record event')
    return response.json()
  },
}

export const $api = createClient(fetchClient)
export { fetchClient }
