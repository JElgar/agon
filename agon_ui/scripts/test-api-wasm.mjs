// Exercise the release bindings with Fetch API fixtures and no live credentials.
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { runnerImport } from 'vite'
import init, { Live } from '../src/wasm/agon_core/agon_core_wasm.js'

const wasm = new URL('../src/wasm/agon_core/agon_core_wasm_bg.wasm', import.meta.url)
await init({ module_or_path: await readFile(wasm) })

const root = 'https://agon.example/api'
const http = fileURLToPath(new URL('../src/lib/http.ts', import.meta.url))
const { module: { createHttpClient } } = await runnerImport(http, { configFile: false })
const client = () => createHttpClient(root, async () => 'test')

// Smoke-test every route against the service's unmodified schema. These are
// structural examples only. Staging tests exercise actual business rules.
const spec = JSON.parse(await readFile(new URL('../../schema.json', import.meta.url)))
function sample(schema) {
  if (schema.$ref) return sample(spec.components.schemas[schema.$ref.split('/').at(-1)])
  if ('default' in schema) return schema.default
  if (schema.enum) return schema.enum[0]
  if (schema.oneOf) return sample(schema.oneOf[0])
  if (schema.allOf) {
    const parts = schema.allOf.filter(part => !Object.keys(part).every(key => key === 'description')).map(sample)
    return parts.length === 1 ? parts[0] : Object.assign({}, ...parts)
  }
  if (schema.format === 'date-time') return '2026-01-01T12:00:00Z'
  if (schema.type === 'array') return [sample(schema.items)]
  if (schema.type === 'object') {
    return Object.fromEntries(Object.entries(schema.properties ?? {})
      .filter(([key, field]) => schema.required?.includes(key) || 'default' in field)
      .map(([key, field]) => [key, sample(field)]))
  }
  if (schema.type === 'string') return 'example'
  if (schema.type === 'boolean') return false
  if (['integer', 'number'].includes(schema.type)) return 1
  throw new Error('Unsupported example schema ' + JSON.stringify(schema))
}

let tested = 0
for (const [path, methods] of Object.entries(spec.paths)) {
  for (const [method, operation] of Object.entries(methods)) {
    const input = { path: {}, query: {} }
    let expectedPath = path
    for (const param of operation.parameters ?? []) {
      const value = param.in === 'path' && param.schema.type === 'string' ? param.name : sample(param.schema)
      input[param.in][param.name] = value
      expectedPath = expectedPath.replace('{' + param.name + '}', value)
    }
    if (operation.requestBody) input.body = sample(Object.values(operation.requestBody.content)[0].schema)
    for (const [status, definition] of Object.entries(operation.responses)) {
      const label = [method, path, status].join(' ')
      const type = Object.keys(definition.content ?? {})[0]
      const data = type ? sample(definition.content[type].schema) : null
      const text = type?.startsWith('text/')
      const payload = type && !text ? JSON.stringify(data) : data
      const requests = []
      globalThis.fetch = async req => {
        requests.push(req)
        return new Response(payload, { status: Number(status), headers: type ? { 'Content-Type': type } : {} })
      }
      const { response, data: result, error } = await client().request(method, path, {
        params: { path: input.path, query: input.query },
        body: input.body,
        parseAs: text ? 'text' : 'json',
      })
      assert.equal(requests[0].headers.get('Authorization'), 'Bearer test', label)
      assert.equal(requests[0].redirect, 'error', label)
      assert.equal(requests.length, 1, label)
      assert.equal(requests[0].method, method.toUpperCase(), label)
      const requestUrl = new URL(requests[0].url)
      assert.equal(requestUrl.pathname, '/api' + expectedPath, label)
      for (const [name, value] of Object.entries(input.query)) {
        assert.deepEqual(requestUrl.searchParams.getAll(name), [value].flat().map(String), label + ' ' + name)
      }
      if (operation.requestBody) assert.deepEqual(await requests[0].json(), input.body, label)
      assert.equal(response.status, Number(status), label)
      assert.deepEqual((response.ok ? result : error) ?? null, data, label)
      tested++
    }
  }
}
console.log('Passed', tested, 'documented responses through the browser HTTP client')

// Keep an explicit registration token even if the active session has changed.
const requests = []
globalThis.fetch = async request => {
  requests.push(request)
  return new Response(null, { status: 204 })
}
const ordinary = client()
await ordinary.POST('/devices', {
  headers: { Authorization: 'Bearer original' },
  body: { push_token: 'example', platform: 'web' },
})
assert.equal(requests[0].headers.get('Authorization'), 'Bearer original')
await assert.rejects(ordinary.GET('/matches/{match_id}', { params: { path: { match_id: '..' } } }))
await assert.rejects(ordinary.GET('/matches', { baseUrl: 'https://external.example/api' }))
assert.equal(requests.length, 1)

const live = new Live(root, 'test')
const event = {
  occurred_at: '2026-01-01T12:00:00Z',
  event: { sport: 'Netball', kind: 'Goal', side_id: 'a', two_points: false },
}
const item = seq => ({ ...event, seq, recorded_by_user_id: 'u1', recorded_at: event.occurred_at })
const pages = [{ items: [item(1)], next_cursor: 'a+/=' }, { items: [item(3)] }]
globalThis.fetch = async request => {
  const url = new URL(request.url)
  assert.equal(url.pathname, '/api/matches/m%2F1/live/events')
  assert.equal(url.searchParams.get('limit'), '50')
  assert.equal(request.headers.get('Authorization'), 'Bearer test')
  assert.equal(request.redirect, 'error')
  const cursor = url.searchParams.get('cursor')
  assert.ok(cursor === null || cursor === 'a+/=')
  return Response.json(pages[cursor === null ? 0 : 1])
}
assert.equal(await live.undoTarget('m/1'), 3)
assert.deepEqual(await live.events('m/1'), [item(1), item(3)])
pages[1] = { items: [] }
assert.equal(await live.undoTarget('m/1'), 1)
globalThis.fetch = async () => Response.json({ items: [] })
assert.equal(await live.undoTarget('m1'), 0)
globalThis.fetch = async () => Response.json(pages[0])
await assert.rejects(live.events('m1'), /repeated live event cursor/)
globalThis.fetch = async () => Response.json({ items: [{ seq: 1 }] })
await assert.rejects(live.events('m1'), /invalid API response/)
globalThis.fetch = async () => Response.json({ message: 'missing' }, { status: 404 })
assert.deepEqual(await live.events('m1'), [])
assert.equal(await live.undoTarget('m1'), 0)
await assert.rejects(live.events('..'), /invalid path/)

const record = () => live.record('m1', 4, event)
const snapshot = { last_seq: 10, score: { type: 'Simple', entries: { a: 1, b: 0 } } }
let attempts = []
let failTwice = false
globalThis.fetch = async request => {
  if (request.method === 'GET') {
    assert.equal(new URL(request.url).pathname, '/api/matches/m1/live/seq')
    return Response.json({ last_seq: 9 })
  }
  attempts.push(await request.json())
  if (failTwice || attempts.length === 1) return Response.json({ message: 'conflict' }, { status: 409 })
  return Response.json(snapshot)
}
await assert.rejects(live.record('m1', 4, { ...event, event: { sport: 'Netball', kind: 'bogus' } }))
assert.equal(attempts.length, 0)
assert.deepEqual(await record(), snapshot)
const expected = [4, 9].map(expected_last_seq => ({ expected_last_seq, events: [event] }))
assert.deepEqual(attempts, expected)
attempts = []
failTwice = true
await assert.rejects(record(), /409/)
assert.deepEqual(attempts, expected)

globalThis.fetch = async () => Response.json({ last_seq: 10, score: { type: 'Unknown' } })
await assert.rejects(record(), /invalid API response/)

// A response outside the declared 409 contract cannot authorize another write.
let malformed = 0
globalThis.fetch = async () => {
  malformed++
  return Response.json({}, { status: 409 })
}
await assert.rejects(record(), /invalid API response/)
assert.equal(malformed, 1)

let dropped = 0
globalThis.fetch = async () => {
  dropped++
  throw new TypeError('connection dropped')
}
await assert.rejects(record())
assert.equal(dropped, 1)

// A failed refresh must stop the write and pass through the server response.
const methods = []
globalThis.fetch = async request => {
  methods.push(request.method)
  if (request.method === 'GET') return new Response('expired', { status: 401 })
  return Response.json({ message: 'stale' }, { status: 409 })
}
await assert.rejects(record(), /401: expired/)
assert.deepEqual(methods, ['POST', 'GET'])
live.free()

const controller = new AbortController()
const anonymous = new Live(root, undefined, controller.signal)
let aborted = false
globalThis.fetch = request => new Promise((resolve, reject) => {
  assert.equal(request.headers.has('Authorization'), false)
  request.signal.addEventListener('abort', () => {
    aborted = true
    reject(request.signal.reason)
  })
  controller.abort()
})
await assert.rejects(anonymous.events('m1'), { name: 'AbortError' })
assert.equal(aborted, true)
anonymous.free()
console.log('Passed typed WASM live workflows and cancellation')
