# Agon client migration

The Rust client, WASM route list and TypeScript types all use the same
local `schema.json` exported by Poem. Git ignores these files.
The Rust integration suite and app builds no longer download the Java
generator from Sonatype.

## Coverage

| Area | Operations |
| --- | ---: |
| Live scoring | 6 |
| Health, accounts, profiles, teams and stats | 23 |
| Matches, metrics, scoring, invitations, joining and waitlists | 39 |
| Feed, follows, comments, likes and notifications | 21 |
| Tournaments, conversions and recurring matches | 29 |
| Media, devices, YouTube and administration | 23 |
| Total | 141 |

Every operation has a typed Rust function, a generated binding route and a
contract smoke test. The [client guide](../agon_client/README.md) explains
the shared response types. [The shared client](../agon_client/src/lib.rs) owns the
live workflows. The service enforces authorization, writes and concurrency.

### Consumers

- **Rust integration suite** calls the typed methods on `client.api()`
  and uses `ApiCall::result` for shared error handling.
  Two negative tests deliberately send malformed JSON shapes through the
  client. Presigned asset transfers use a separate, unauthenticated transport.
- **Web** keeps TypeScript inference and React Query cache keys. An
  `openapi-fetch` middleware passes the method, path template and inputs to
  [the browser binding](../agon_core_wasm/src/lib.rs). It calls
  `agon_client::Client::execute`, the same entry point as UniFFI.
  [The Fetch transport](../agon_client/src/fetch.rs) checks the method
  and route against a generated list and calls Fetch once per operation. TypeScript checks callers at compile time. Most response bodies
  pass through without Rust model validation. The host resolves the session, forwards cancellation
  and handles invalidation. Push registration uses the initiating session.
  Sign-out keeps a browser `keepalive` request to unregister the outgoing
  device. External uploads, redirects and authentication stay in the host.
- **iOS and Android** get `apiRequest` and `liveRequest` via UniFFI. The
  existing native apps had no Agon HTTP callers to replace. The async bridge
  runs on Tokio and cancels its task when the foreign future is dropped.
  `LiveAction` separates sequence, undo target, reads, record, undo and amend.
  Sport payloads and reply bodies use JSON at the language boundary. The
  native host supplies the API root and current session per operation.
- **Garmin** keeps its serialized Connect IQ request queue. Its retry now
  preserves the event timestamp and requires a successful sequence refresh.
  Rust tests cover independent examples of its football payloads. The watch
  cannot run the Rust bindings.

### Scoring rules

The append counter comes from `GET /matches/{match_id}/live/seq`. Undo
targets the last surviving event. These diverge after a delete. The client
drains the log in order and rejects repeated cursors. Strict batch append
sends once. A single new action may refresh the counter and retry once
after a definite 409. Timeouts and dropped responses are ambiguous. Refresh
the log before a user decides whether to try again. Never mirror a write
through a second client.

## How the client is built

Both bindings use a method and path allowlist built from Poem's schema.
UniFFI sends ordinary JSON requests through reqwest and returns the status
and unmodified body. Native Rust workflows call the typed Progenitor methods.
Browser builds use Fetch and TypeScript for the full endpoint types. The shared workflow
reads just the event list, cursor and sequence fields it needs. Adding a
workflow means implementing its individual HTTP operations in each
transport and writing its decisions once in `agon_client`.

`npm run build:wasm` uses the workspace's `wasm` profile for size optimization
and link-time optimization across crates. The published module omits the
debug name section. For readable function names during profiling, omit
`--remove-name-section` when running wasm-bindgen.

## API compatibility

Deploy the service before clients that expect the new response types.
Pairing still uses 202 while pending and 200 with a top-level `access_token`
when paired. Both results include a `status` tag. Pairing errors and the
declared errors for joining a match, responding to invitations, deciding
join requests and moving players in from the waitlist use JSON
`{kind, message}`. Existing 409 roster codes and HTTP statuses are unchanged.
Clients that display plain text errors on these operations should read
`message`. Other operations can still return plain text.

## Verification and release

Run from the repository root with `protoc`, the workspace Rust toolchain, the
`wasm32-unknown-unknown` target and wasm-bindgen CLI 0.2.100 installed.

```sh
make generate-api-spec
cargo test --locked -p agon_client -p agon_core_mobile
cargo test --locked --manifest-path agon_tests/Cargo.toml --no-run
agon_core_mobile/generate.sh
cd agon_ui
npm ci
npm run generate
npm run build:wasm
node scripts/test-api-wasm.mjs
npm run build
```

The WASM check uses synthetic examples from the unmodified service schema
and verifies 406 documented HTTP responses, including the tagged device
pairing 202 and six JSON roster conflicts. These checks exercise routing,
query encoding, request bodies, response status, content type and decoding.
They do not exercise real authorization or persistence.

Before production rollout, run the existing authenticated integration and
browser suites against staging. Exercise the native builds on both platforms
and simultaneous watch and browser scoring. Verify sign-out, a dropped
response, a second conflict and consecutive undos. Check compressed WASM
transfer and first authenticated request latency on a mobile connection.
If scoring diverges or an operation duplicates, stop the rollout, reconcile
outstanding writes against the server log and redeploy the previous app
artifact. No database migration or server protocol change is required.
