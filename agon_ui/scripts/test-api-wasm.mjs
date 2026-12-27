// Exercise the release bindings with Fetch API fixtures and no live credentials.
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import init, { apiRequest } from '../src/wasm/agon_core/agon_core_wasm.js'

const wasm = new URL('../src/wasm/agon_core/agon_core_wasm_bg.wasm', import.meta.url)
await init({ module_or_path: await readFile(wasm) })

const root = 'https://agon.example/api'
// reqwest reads Response.url, which is empty on synthetic Responses.
function fetched(request, response) {
  return Object.defineProperty(response, 'url', { value: request.url })
}
const calls = []
globalThis.fetch = async request => {
  calls.push(request)
  return fetched(request, Response.json({ items: [] }))
}
const query = { team_id: ['a', 'b'], limit: 3, q: 'a & b', open: false }
const result = JSON.parse(await apiRequest(root, 'test', 'GET', '/matches', JSON.stringify({ query })))
assert.equal(result.status, 200)
assert.deepEqual(JSON.parse(result.body), { items: [] })
assert.equal(calls.length, 1)
assert.equal(calls[0].headers.get('Authorization'), 'Bearer test')
const url = new URL(calls[0].url)
assert.equal(url.pathname, '/api/matches')
assert.deepEqual(url.searchParams.getAll('team_id'), query.team_id)
assert.equal(url.searchParams.get('q'), query.q)
assert.equal(url.searchParams.get('open'), 'false')

globalThis.fetch = async request => {
  calls.push(request)
  return fetched(request, Response.json({ status: 'pending' }, { status: 202 }))
}
const body = { code: 'ABC123' }
const paired = JSON.parse(await apiRequest(root, undefined, 'POST', '/devices/pair', JSON.stringify({ body })))
assert.equal(paired.status, 202)
assert.deepEqual(JSON.parse(paired.body), { status: 'pending' })
assert.equal(calls.length, 2)
assert.equal(calls[1].headers.has('Authorization'), false)
assert.equal(calls[1].method, 'POST')
assert.deepEqual(await calls[1].json(), body)

await assert.rejects(apiRequest(root, 'test', 'GET', 'https://external.example', '{}'))
assert.equal(calls.length, 2)

const controller = new AbortController()
let aborted = false
globalThis.fetch = request => new Promise((resolve, reject) => {
  request.signal.addEventListener('abort', () => {
    aborted = true
    reject(request.signal.reason)
  })
  controller.abort()
})
await assert.rejects(apiRequest(root, undefined, 'GET', '/matches', '{}', controller.signal))
assert.equal(aborted, true)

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
    for (const [status, response] of Object.entries(operation.responses)) {
      const label = [method, path, status].join(' ')
      const type = Object.keys(response.content ?? {})[0]
      const data = type ? sample(response.content[type].schema) : null
      const text = type?.startsWith('text/')
      const payload = type && !text ? JSON.stringify(data) : data
      const requests = []
      globalThis.fetch = async req => {
        requests.push(req)
        return fetched(req, new Response(payload, { status: Number(status), headers: type ? { 'Content-Type': type } : {} }))
      }
      const reply = JSON.parse(await apiRequest(root, 'test', method.toUpperCase(), path, JSON.stringify(input))
        .catch(err => { throw new Error(label, { cause: err }) }))
      assert.equal(requests.length, 1, label)
      assert.equal(requests[0].method, method.toUpperCase(), label)
      const requestUrl = new URL(requests[0].url)
      assert.equal(requestUrl.pathname, '/api' + expectedPath, label)
      for (const [name, value] of Object.entries(input.query)) {
        assert.deepEqual(requestUrl.searchParams.getAll(name), [value].flat().map(String), label + ' ' + name)
      }
      if (operation.requestBody) assert.deepEqual(await requests[0].json(), input.body, label)
      assert.equal(reply.status, Number(status), label)
      assert.equal(reply.content_type, type?.split(';')[0] ?? '', label)
      assert.deepEqual(text ? reply.body : JSON.parse(reply.body), data, label)
      tested++
    }
  }
}
console.log('Passed', tested, 'documented responses through the release WASM client')

// Exercise the shared live workflows through the Fetch transport.
const live = async (action, args = {}) => JSON.parse(await apiRequest(
  root, 'test', 'LIVE', action, JSON.stringify({ match_id: 'm1', ...args }),
))
const pages = [ { items: [{ seq: 1 }], next_cursor: 'a+/=' }, { items: [{ seq: 3 }] } ]
globalThis.fetch = async request => {
  const cursor = new URL(request.url).searchParams.get('cursor')
  assert.ok(cursor === null || cursor === 'a+/=')
  return Response.json(pages[cursor === null ? 0 : 1])
}
assert.equal(JSON.parse((await live('undoTarget')).body), 3)
assert.deepEqual(JSON.parse((await live('events')).body), [{ seq: 1 }, { seq: 3 }])
pages[1] = { items: [] }
assert.equal(JSON.parse((await live('undoTarget')).body), 1)
globalThis.fetch = async () => Response.json({ items: [] })
assert.equal(JSON.parse((await live('undoTarget')).body), 0)
globalThis.fetch = async () => Response.json(pages[0])
await assert.rejects(live('events'))

const event = {
  occurred_at: '2026-01-01T12:00:00Z',
  event: { sport: 'Netball', kind: 'Goal', side_id: 'a', two_points: false },
}
const record = () => live('record', { expected_last_seq: 4, event })
const attempts = []
globalThis.fetch = async request => {
  if (request.method === 'GET') {
    assert.equal(new URL(request.url).pathname, '/api/matches/m1/live/seq')
    return Response.json({ last_seq: 9 })
  }
  attempts.push(await request.json())
  return Response.json({ message: 'conflict' }, { status: 409 })
}
assert.equal((await record()).status, 409)
assert.deepEqual(attempts, [4, 9].map(expected_last_seq => ({ expected_last_seq, events: [event] })))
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
const expired = await record()
assert.equal(expired.status, 401)
assert.equal(expired.body, 'expired')
assert.deepEqual(methods, ['POST', 'GET'])
