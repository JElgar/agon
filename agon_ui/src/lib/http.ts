import createFetchClient from 'openapi-fetch'
import type { paths } from '@/types/api'

export function createHttpClient(root: string, accessToken: () => Promise<string | undefined>) {
  const client = createFetchClient<paths>({ baseUrl: root, redirect: 'error' })
  client.use({
    async onRequest({ request, params }) {
      const segments = Object.values(params.path ?? {})
      if (!request.url.startsWith(root + '/') || segments.some(value => ['', '.', '..'].includes(String(value)))) {
        throw new Error('Invalid API path')
      }
      if (!request.headers.has('Authorization')) {
        const token = await accessToken()
        if (token) request.headers.set('Authorization', `Bearer ${token}`)
      }
      request.signal.throwIfAborted()
    },
  })
  return client
}
