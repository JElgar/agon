# Agon HTTP client

`agon_client` is the shared Rust client. Build it with Cargo from the pinned
[contract](api.json). Application builds do not need the service, a JVM, or a
code generator installation.

```rust
use agon_client::{Client, Event, api};
use agon_core::football::LiveEvent;

async fn count_cards(client: &Client, id: &str) -> Result<usize, agon_client::Error> {
    let events = client.live_events(id).await?;
    Ok(events.iter().filter(|entry| {
        matches!(entry.event, Event::Football(LiveEvent::Card(_)))
    }).count())
}
```

Construct a client with `Client::new(api_root, token)` for one session or
`Client::anonymous(api_root)` for a public request. Include the API prefix
in the root. Change clients when credentials change. Native requests have
a 30-second timeout and reject redirects. Keep external uploads separate.

## Adding an endpoint

1. Update the Poem service and run `make generate` at the repository root.
   This refreshes the client snapshot and the UI's TypeScript types.
2. Use the generated function in `agon_client::api`, for example
   `api::matches_match_id_get(&client, id).await?`. Parameters follow the
   service contract order. All body and response types are in `models`.
   Use `cargo doc --no-deps -p agon_client` to browse the signatures.
3. Put reusable request orchestration on `Client`. Keep pure rules in
   `agon_core` and user interface state in the host.
4. Run `cargo test --locked -p agon_client` and
   `cargo test --locked --manifest-path agon_tests/Cargo.toml --no-run`.
   See [cross-platform checks](../docs/client-migration.md).

## Generation details

`snapshot.py` assigns missing operation IDs, strips prose and simplifies
description-only reference wrappers. CI compares the result to a freshly
exported schema. `build.rs` uses Progenitor privately and checks the operation
count. It preserves optional collections so an omitted PATCH field differs
from an explicit empty array. Named Serde variants come from the OpenAPI
discriminator mapping. For live events, `Event` selects the sport and then
reuses the corresponding `agon_core` enum to decode `kind` on the same object.

Progenitor accepts only one payload type in each success or error group.
The generator checks and removes seven secondary responses from its in-memory
view. The client interprets their raw responses as `Pairing::Pending` for
empty 202 or `Error::Conflict(RosterConflict)` for JSON 409. Other HTTP
errors retain their status and message. Transport and decoding errors have
no HTTP status. The binding dispatcher accepts only known method and path
templates. Rust callers use the typed API directly.
