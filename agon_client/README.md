# Agon HTTP client

Install `protoc`. Run `make generate-api-spec` at the repository root before
the first Cargo build and after API changes. This compiles the service and exports its
OpenAPI document to the ignored `schema.json` without starting a server.
Cargo generates the Rust client in its build directory.

[Client](src/lib.rs) owns pagination, undo selection and conflict recovery.
The [native adapter](src/client.rs) uses Progenitor and typed models.
The [browser adapter](src/fetch.rs) uses Fetch and reads just the response
fields the workflows need. Both bindings call the same `Client::execute`.
The typed Rust API below is available in native builds.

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
   This refreshes the local schema and the UI's TypeScript types.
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

CI exports the schema from the service on each build. `build.rs` assigns
missing operation IDs and simplifies description-only reference wrappers
in memory before running Progenitor. It checks the operation count
and preserves optional collections so an omitted PATCH field differs from
an explicit empty array. Named Serde variants come from the OpenAPI
discriminator mapping. For live events, `Event` selects the sport and then
reuses the corresponding `agon_core` enum to decode `kind` on the same object.

Progenitor accepts only one payload type in each success or error group.
The generator checks and removes seven secondary responses from its in-memory
view. The client interprets their raw responses as `Pairing::Pending` for
empty 202 or `Error::Conflict(RosterConflict)` for JSON 409. Other HTTP
errors retain their status and message. Transport and decoding errors have
no HTTP status. The binding dispatcher accepts only known method and path
templates. Rust callers use the typed API directly.
