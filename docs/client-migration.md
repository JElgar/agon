# Agon client migration

The Rust client, Fetch methods and TypeScript types all use the same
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

Every operation has typed Rust methods on both targets and a browser
contract smoke test. The [client guide](../agon_client/README.md) explains
the shared response types. [The shared client](../agon_client/src/lib.rs) owns the
live workflows. The service enforces authorization, writes and concurrency.

### Consumers

- **Rust integration suite** calls the typed methods on `client.api()`
  and uses `ApiCall::result` for shared error handling.
  Two negative tests deliberately send malformed JSON shapes through the
  client. Presigned asset transfers use a separate, unauthenticated transport.
- **Web** uses [openapi-fetch](../agon_ui/src/lib/http.ts) with generated
  TypeScript types for ordinary requests. This keeps React Query keys stable
  and lets the first authenticated request run before loading WASM.
  [Live scoring](../agon_core_wasm/src/live.rs) exposes typed `events`,
  `undoTarget` and `record` methods. Rust validates complete events and
  score snapshots, including the nested sport and event kind. The host
  supplies the active session and cancellation signal. Push registration
  uses the initiating session. Sign-out keeps a browser `keepalive` request
  to unregister the outgoing device. External uploads, redirects and
  authentication stay in the host.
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

Poem supplies operation IDs and the wire contract. Progenitor supplies
Rust models for both targets. Shared workflows use the same named methods
and `ApiCall::result` on both. Cargo selects Progenitor with reqwest on
native targets and generated calls to [Fetch](../agon_client/src/fetch.rs)
on WASM. Native tests type-check every browser signature against Progenitor.
Only UniFFI uses the method and path allowlist and generic JSON reply.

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

The browser check uses synthetic examples from the service schema for
406 documented responses through the ordinary TypeScript client. It then
exercises the release WASM module with mocked Fetch responses for pagination,
undo, cancellation, conflict recovery and invalid payloads. These checks
use no live credentials and do not exercise persistence.

Before production rollout, run the existing authenticated integration and
browser suites against staging. Exercise the native builds on both platforms
and simultaneous watch and browser scoring. Verify sign-out, a dropped
response, a second conflict and consecutive undos. Check compressed WASM
transfer and first authenticated request latency on a mobile connection.
If scoring diverges or an operation duplicates, stop the rollout, reconcile
outstanding writes against the server log and redeploy the previous app
artifact. No database migration or server protocol change is required.
