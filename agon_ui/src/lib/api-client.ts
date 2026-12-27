import createClient from 'openapi-react-query'
import type { components } from '@/types/api'
import type { NewScoringEvent } from '@/types/live'
import { Live } from '@/wasm/agon_core/agon_core_wasm'
import { loadAgonCore } from './agonCore'
import { auth } from './auth'
import { createHttpClient } from './http'

const root = new URL('/api', window.location.origin).href
const fetchClient = createHttpClient(root, async () => (await auth.getSession())?.access_token)

// A push token belongs to the session that started registration.
export async function registerDevice(body: components['schemas']['RegisterDeviceInput'], token: string) {
  const { response } = await fetchClient.POST('/devices', {
    body,
    headers: { Authorization: `Bearer ${token}` },
  })
  return response
}

async function withLive<T>(run: (client: Live) => Promise<T>, signal?: AbortSignal) {
  const [, session] = await Promise.all([loadAgonCore(), auth.getSession()])
  signal?.throwIfAborted()
  const client = new Live(root, session?.access_token, signal)
  try {
    const value = await run(client)
    signal?.throwIfAborted()
    return value
  } finally {
    client.free()
  }
}

export const live = {
  events: (id: string, signal?: AbortSignal) =>
    withLive(client => client.events(id), signal),
  undoTarget: (id: string, signal?: AbortSignal) =>
    withLive(client => client.undoTarget(id), signal),
  record: (id: string, expected: number, event: NewScoringEvent) =>
    withLive(client => client.record(id, expected, event)),
}

export const $api = createClient(fetchClient)
export { fetchClient }
