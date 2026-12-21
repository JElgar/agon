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
use agon_client::{Client, Event};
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

1. Give the Poem handler a unique, stable `operation_id` such as `get_match`.
   Run `make generate` at the repository root to refresh the local schema
   and TypeScript types.
2. Import `agon_client::ApiCall` and call the Progenitor method directly,
   for example `client.api().get_match(id).result().await?`. The extension
   unwraps the body and converts failures to `agon_client::Error`.
   Pass path parameters in URL order, query parameters in alphabetical
   order and the borrowed body last. Request and response types are in
   `agon_client::models`. Use `client.pair_device(&input).await?` for pairing
   so the caller sees both `Pairing::Pending` and `Pairing::Paired`.
3. Put reusable request orchestration on `Client`. Keep pure rules in
   `agon_core` and user interface state in the host.
4. Run `cargo test --locked -p agon_client` and
   `cargo test --locked --manifest-path agon_tests/Cargo.toml --no-run`.
   See [cross-platform checks](../docs/client-migration.md).

## Generation details

Poem declares operation IDs, discriminator mappings and nullable collections.
Use `#[oai(nullable)]` on optional collections that accept null. This keeps
an omitted PATCH field distinct from an explicit empty array in Progenitor.
The service test checks that every operation has a unique ID.

Progenitor generates the tagged models. The one replacement is
`LiveEventInput`. Its `Event` selects the sport and reuses the matching
`agon_core` enum to decode `kind` on the same object. The native build
also unwraps references with description-only `allOf` wrappers to avoid
duplicate Rust types.

Progenitor 0.11 accepts one payload type per success or error group.
The native generator omits the empty pairing 202 and JSON roster 409
responses only from its private input. The client decodes them as
`Pairing::Pending` and `Error::Conflict(RosterConflict)`. Poem still
documents every status and body for all consumers. The generated UniFFI
dispatcher accepts only known method and path templates.
