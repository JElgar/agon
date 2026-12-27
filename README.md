# Agon

## Native apps

See [mobile development](docs/mobile.md) for the SwiftUI and Jetpack Compose projects, shared Rust bindings, design tokens and UI tests.

## Shared API client

Integration tests, native bindings and the browser use the [shared Rust client](agon_client/README.md).
Shared workflows use Progenitor models with reqwest on native targets and
[Fetch](agon_client/src/fetch.rs) in the browser. Ordinary web requests use
the TypeScript types generated from the same schema.
Install `protoc` for the schema export.
Run `make generate-api-spec` before building the clients with Cargo and after
changing the service contract. For web development, `make generate` also
refreshes TypeScript types. Both outputs are ignored by Git. See [migration and release checks](docs/client-migration.md).

## Working on the Rust API

Start in [the route registry](agon_service/src/api/mod.rs) to find the
module for a feature. [main.rs](agon_service/src/main.rs) handles the CLI,
service configuration and server startup.

| Task | Where to look |
| --- | --- |
| Change an endpoint or its status codes | [Feature handlers](agon_service/src/api/) |
| Change how a match is created or updated | [Match routes and write handlers](agon_service/src/api/matches/) |
| Change a shared request or response type | [Models](agon_service/src/models/) and [record mapping](agon_service/src/mapping.rs) |
| Check who can call an endpoint | [Token scopes](agon_service/src/access.rs) and [permissions](agon_service/src/permissions.rs) |
| Resolve profiles, sides or score details | [Hydration helpers](agon_service/src/hydrate.rs) |

Keep all HTTP methods for a path in one `#[OpenApi]` implementation.
Poem can serve routes across separate implementations while omitting methods
from the generated client schema. Run `cargo test -p agon_service` to check
the generated spec against every registered operation.

## Run

```
cp .env.example .env
docker compose up -d
make run
```

`docker compose up -d` starts everything: OpenSearch, local Supabase Auth,
Temporal, DynamoDB Local, SQS (ElasticMQ), S3 (MinIO). DynamoDB/SQS/S3 stay
real/cloud for `agon_service`/`agon_worker` unless you point them at the
local stack — see `local/README.md`. For a fully local UI e2e run, see
`agon_ui/e2e/README.md`'s "Running fully local" section.

## Test

```
make test
```

Needs a running `agon_service` (`make run`) and, since `agon_tests` talks to
real DynamoDB by default, either real AWS credentials or a local table:
uncomment `AWS_ENDPOINT_URL` in `.env` — see `local/README.md`'s
`local/dynamodb/` section. Worker-dependent tests (search indexing, feed
fan-out) additionally need `agon_worker` and `local/dynamodb-stream-bridge`
(`make run-worker` / `make run-stream-bridge`) running. That leaves only the
asset-upload tests (`upload_*_end_to_end`, `attach_*`) still failing — a
separate known gap, see `local/README.md`'s "S3 (asset uploads)" section.

## TODO

- Random team assignment
    - Change the API so players are taking in a separate list and contain a team id/index, then we can support random 
- Join/share games
    - UI for groups looking for games
    - UI for ringers looking for games
    - UI for games looking for ringers
- Limit max number of accepted invites per team
- Add API validation for number of teams e.g. ensure always 1 or 2
- Add an list of notiifaction - e.g. you have a notifaction
- Check for conflicts with other games
- Calendar/schedule view
- ICS
- Recurring
    - Store game metadata separtely (for all games) so updating a recurring (excluding dates/times) is a single record
- Location
    - Allow users to type to find location
    - Show location on the map
    - Add in Agon venues which we book for them

- Notifications
- Game announcements

## Database schema

### User

- id
- name
- email

### Group

- id
- name

### Group invite

- group_id
- user_id

### Group membership

- group_id

### Game series

- id
- name
- default team/group invites
- default location
- default duration

- start date
- end date -> optional
- schedule -> optional if recurring

### Game instance

- game_series_id
- start time
- overrides for defaults from series

### Venue

- id
- long, lat
- 

## Opertaions

- Create game (optionally recurring)
    - This creates a game series and one/many game instances
    - It can include a deafult venue
- Upgate game
- Get game
- List user games
    - Filter between given date range

- Submit game result

- Sign up/in
- Update profile
