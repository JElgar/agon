# Agon client migration

The repository now builds `agon_client` directly from the checked-in Poem
contract. The Rust integration suite and app builds no longer download the
Java generator from Sonatype. The public OpenAPI document remains the source
for external consumers and generated TypeScript types.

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
the generator overrides. Native workflows live on `Client`. The
service still enforces authorization, writes and concurrency.

### Consumers

- **Rust integration suite** uses `agon_client::api` and the shared models.
  Two negative tests deliberately send malformed JSON shapes through the
  client. Presigned asset transfers use a separate, unauthenticated transport.
- **Web** keeps TypeScript inference and React Query cache keys. An
  `openapi-fetch` middleware passes the method, path template and inputs to
  [the browser binding](../agon_core_wasm/src/web_api.rs). It checks the
  method and route against a generated list and calls Fetch once per HTTP
  operation. TypeScript checks callers at compile time. Most response bodies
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

## Draft review

The browser and native clients currently implement the live pagination and
conflict recovery loops separately. Before rollout, decide whether to move
those decisions into shared Rust functions. Keep the browser independent of
Progenitor's generated request and response codecs when sharing these rules.

## Verification and release

Run from the repository root with the workspace Rust toolchain, the
`wasm32-unknown-unknown` target and wasm-bindgen CLI 0.2.100 installed.

```sh
make generate-api-spec
python3 agon_client/snapshot.py --check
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
and verifies 406 documented HTTP responses, including the empty device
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
