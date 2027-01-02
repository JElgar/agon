# OpenSearch: match, per-player stats, users and teams store

**Status: synced, with seven read endpoints.** The worker keeps OpenSearch in
sync. `GET /teams/{id}/summary` and `GET /teams/{id}/leaderboard` read the
match data (see [Reads](#reads)), and so does `GET /users/{id}/summary`; the
UI reads player stats only through that endpoint. The whole admin panel's user resource —
`GET /admin/stats` (total-users count) and `GET /admin/users` (search/browse)
— reads the `users` index, and so does the user-facing `GET /users/search`. `GET /teams/search` reads the
`teams` index.
DynamoDB is the source of truth throughout, and every index
here can be rebuilt from it at any time.

## What's stored

| Index (read alias) | One document per | Used for |
|---|---|---|
| `matches` | match, any status: kind, tournament with round (and bracket slot for cups), whether it has an open-join policy (`open`) and currently has room for another individual arrival (`open_has_space`, same approximation as `agon_services_core::dao::open_join::open_has_space`). Each side is nested: team, roster (account holders), outcome, its scoreline under `sides.result.<sport>` (football goals for/against, cricket runs and wickets for/against), and the sport's own counters under `sides.stats.<sport>` (its players' `match_stats.stats` summed; football's `clean_sheets` is the side's, once) | team records, scorelines for/against, recent results, head-to-head, match lists, per-side sport breakdowns (cricket wickets, football assists, ...) |
| `match_stats` | player per **confirmed** match: team, opponent teams, kind, tournament, round and series, sport, ranked, W/D/L, the sport's own counters under `stats.<sport>` | leaderboards, top performers, any per-player slice |
| `users` | user: id, name (text), email (text), creation time, admin flag | the admin panel's total-users count and its user search/browse (`GET /admin/stats`, `GET /admin/users`, `agon_service/src/admin/mod.rs`) |
| `teams` | searchable team: id, name (text), creation time. Tournament squad teams are never indexed | `GET /teams/search` (`agon_service/src/api/teams.rs`) |

- `open`/`open_has_space` and the roster/outcome id lists (`roster_ids`,
  `winning_/losing_/drawing_participant_ids`) exist for `GET /matches`.
  `roster_ids` holds every player id and user id on the roster whatever the
  invitation status (so the `participant` filter finds a match by either id),
  while `participant_ids` is only account holders who took a spot. The outcome
  lists let a hit report whether the queried participant won, lost or drew
  without a second lookup.
- The document builders are in `agon_services_core/src/opensearch/docs.rs`, with their
  unit tests.
- The mappings are in `agon_services_core/src/opensearch/schema.rs`.
- Each sport's counters are its own type in its sport file
  (`agon_services_core::sports::<sport>`, `SportRecord::MatchStatsRecord`),
  built from the same per-match contribution as lifetime stats. The
  mapping lists each sport's fields explicitly
  (`SportRecord::MATCH_STATS_FIELDS`), and the reads sum only the asked-for
  sport's fields into that type. A side's scoreline (`result`) works the
  same way (`SportRecord::SideResultRecord`, read from the confirmed score).
  A generic sport (tennis, badminton, ...) has neither, only W/D/L.
- Players without an Agon account appear in a side's player count but get no
  stats row, because they have no stats identity.

`kind` is derived for now (`league` / `cup` from the tournament format, `squad`
when every side is the same team, `friendly` when at least one side has a team,
otherwise `pickup`), until match setup stores it. There's no separate `year`
field: anything that needs to bound records to a period filters `starts_at`
directly with a UTC `from`/`to` range, the same shape as `GET /matches` — the
API is timezone agnostic, so this never reads `starts_at` in a tournament's
own timezone.

## Client and typing

`agon_services_core::opensearch::OpenSearchClient` wraps the official
[`opensearch`](https://crates.io/crates/opensearch) crate. That crate is
untyped for bodies (JSON in, JSON out), so the typing lives in our module, and
callers never build query JSON themselves:
- **Documents** are typed structs in `docs.rs`.
- **Index shapes** are defined once, in `schema.rs`.
- **Read queries**, when they arrive, will be typed functions returning typed
  rows in the same module.

## How it stays in sync

The DynamoDB-stream pipeline fans every change event out into one SQS
message per action onto the shared **`agon-actions`** queue
(`agon_worker::action_consumer`), so a failure in any one action only
redelivers that action's own message, never its neighbours'. OpenSearch
syncing is one of those actions like any other: `handlers/
opensearch.rs::target_for` is a pure (no I/O) decision — does this match
`#META`/roster write, this user `#PROFILE` write, or this team `#META` write
call for a sync, and for what target — and `action_consumer::ActionConsumer`'s
`Action::OpenSearchSync` case runs `opensearch_sync::sync`
(`agon_services_core::opensearch::sync_match`/`sync_user`/`sync_team`) for it:
1. Index the match document and its player rows in one bulk request (or just
   the one document, for a user or team sync).
2. For a match: delete any of that match's player rows that no longer apply.
   For a user or team: remove its document if the record is gone (or, for a
   team, is a tournament squad).

Likes and comments rewrite a match's `#META` too. When the only change is to
those counters, `target_for` skips it without a DynamoDB read.

The fan-out is one `SendMessageBatch` call, and it only sends the actions
whose `applies` check accepts the event (a like on a match only reaches
notify; a user notification only reaches push). SQS batches aren't atomic, so
if the call or any entry fails the event isn't acked and is fanned out again;
handlers are idempotent, so the repeats are harmless. Each handler still
re-checks the event itself, so a too-broad `applies` costs only a no-op
message.

OpenSearch syncing used to sit on its own dedicated queue with a longer
visibility timeout, on the theory that it needed more tolerance for a blip
than the other handlers. In practice there's no real difference: every
action here is idempotent, async background work that nothing is waiting on
synchronously, so a fast handler retrying after 10 minutes instead of 60
seconds on a failure costs nothing. That split bought isolation nothing
actually needed, so it's gone — `agon-actions` now uses one setting for
everything:
- Its visibility timeout (10 minutes) and redrive policy
  (`maxReceiveCount: 3`) are the retry for every action — roughly 30 minutes
  of tolerance for a blip (OpenSearch included) before a message moves to
  `agon-actions-dlq`.
- Each OpenSearch sync attempt re-syncs from DynamoDB's *current* state, so a
  late or duplicate attempt never writes stale data.
- Without `OPENSEARCH_URL` set (e.g. local dev without OpenSearch), syncing
  is simply off — `Action::OpenSearchSync` messages are acked as no-ops —
  there's no inline fallback any more.

Watch the `agon-actions-dlq` queue's depth (`ApproximateNumberOfMessages`) —
an OpenSearch target landing there means OpenSearch was unreachable for
longer than the retry window and needs a look; run the backfill
(`--match <id>` / `--resume`) to repair it once OpenSearch is healthy again.
There's no Grafana alert wired to that depth yet (alerting is off for this
stack — see `agon_infra`'s `kube-prometheus-stack` config); for now, watch it
via the AWS console or `aws sqs get-queue-attributes`.

`OPENSEARCH_URL` is required by both `agon_worker` and `agon_service`: either
refuses to start without a valid one (the worker also exits if an index can't
be created). Optional settings: `OPENSEARCH_USERNAME`, `OPENSEARCH_PASSWORD`
and `OPENSEARCH_INDEX_PREFIX`.

## Running it

**Local:** `docker compose up -d opensearch`, then set
`OPENSEARCH_URL=http://localhost:9200` (already in `.env.example`). On Linux, the
host needs `vm.max_map_count` of at least 262144. Many distros already ship
more, so check `sysctl vm.max_map_count` first and only then run
`sudo sysctl -w vm.max_map_count=262144`. The container uses about 900 MiB.

**Fully local, with DynamoDB Local:**

```bash
docker compose up -d dynamodb-local dynamodb-local-init opensearch
make test-opensearch-local       # both integration tests below
make backfill-opensearch-local   # backfill from DynamoDB Local's `agon` table
```

Both targets set `AWS_ENDPOINT_URL=http://localhost:8002` with dummy
credentials, so they can't reach a real table whatever `.env` says. DynamoDB
Local is in-memory and starts empty, so the backfill only has something to
index once you've created matches locally, for example by running
`agon_service` and `agon_worker` against the local stack (`local/README.md`).

**Cluster (`agon_infra`):** a single-node Deployment, a 10Gi PVC and the
`opensearch` Service.
- It's in-cluster only, with no ingress and the security plugin off.
- The worker gets `OPENSEARCH_URL=http://opensearch:9200`.
- Pulumi also sets `vm.max_map_count` on the node.

It's always deployed. Optional stack config:

| Key | Default | |
|---|---|---|
| `opensearchStorage` | `10Gi` | PVC size |
| `opensearchJavaOpts` | `-Xms1g -Xmx1g` | Heap. The pod requests 1.5 GiB and is limited to 2.5 GiB |

**Check node memory before the first `pulumi up`.** OpenSearch is the largest
thing on the node.

## Backfill

`agon_worker backfill-opensearch` rebuilds every match's and user's documents
from DynamoDB, in the same run. It's idempotent, so it's safe to re-run at any
time.

```bash
agon_worker backfill-opensearch                  # everything, then point the aliases at this version
```

```bash
agon_worker backfill-opensearch --match m_123 --match m_456   # repair specific matches (aliases untouched)
```

```bash
agon_worker backfill-opensearch --resume <cursor> --resume-users <cursor> --resume-teams <cursor>   # continue from logged cursors
```

Other flags:
- `--concurrency N`: matches, users and teams synced in parallel (each has its own pool). Default 8.
- `--page-size N`: ids per page read from the entity index. Default 500.
- `--no-swap`: fill the indices without moving the aliases.
- `--delete-old`: after the swap, delete the superseded index versions.

`--match` targets specific matches only — there's no analogous per-user flag
yet, since nothing has needed to repair one user's document in isolation.

It needs only `AGON_TABLE_NAME`, AWS credentials and the `OPENSEARCH_*`
variables, not the worker's SQS or Temporal settings.
- **In the cluster:** run it as a one-off pod from the worker image, with the
  same `aws-credentials` secret and `OPENSEARCH_URL`.
- **Locally:** `make backfill-opensearch-local` reads DynamoDB Local. Plain
  `cargo run -p agon_worker -- backfill-opensearch` reads whatever DynamoDB the
  `AWS_*` settings point at.

It lists matches, users and teams from the entity index (GSI4), not a table scan. On
a table that predates the index, run the entity-index migration first
(`claude/entity-index-migration`), or items without index keys are skipped.
`--match` reads matches directly and doesn't need the index.

It logs `reading dynamodb` with the table and endpoint before it does
anything, so check that line when you're not sure which table you're on.

The aliases only move if every match *and* every user succeeded. Failures are
logged with their ids; fix the cause and re-run.

## Reads

`agon_services_core::opensearch::team_stats`, `::user_stats` and `::users`
hold the typed queries. Each is a pure query builder plus a pure response
parser, unit-tested without a cluster; `team_stats`'s also run against a real
cluster in `tests/opensearch_team_stats.rs`. Callers never build query JSON.

| Endpoint | Index | What it reads |
|---|---|---|
| `GET /teams/{id}/summary?sport=&from=&to=` (`agon_service/src/team_stats.rs`) | `matches` | One aggregation for the record per kind (league, cup, friendly, plus `record` = all three, and squad games), each kind's `sides.result.<sport>` scoreline summed into `result` and `sides.stats.<sport>` counters into `stats` (bounded to `from`/`to` when given), and external matches in the last 12 months (picks `layout`: `standard` from 3, else `squad`). Two small searches for the last 10 results (`recent_results` and streak; each result's score is read from DynamoDB in its sport's own shape, as on the feed) and the next scheduled match |
| `GET /teams/{id}/leaderboard?sport=&scope=&tournament_id=&from=&to=` (`agon_service/src/team_stats.rs`) | `match_stats` | A `terms` aggregation per player summing W/D/L and the sport's `stats.<sport>` counters. Names and avatars from `batch_get_users`, and `is_member` from the member list (non-members are ringers) |
| `GET /matches?q=&participant=&team_id=&team_match=&match_type=&status=&open=&open_has_space=&kind=&tournament_id=&from=&to=&sort=&cursor=&limit=` (`agon_service/src/api/matches/mod.rs`) | `matches` | One filtered search (`agon_services_core::opensearch::matches::search_query`). `q` is a typo-tolerant name match: `bool_prefix` with `fuzziness: AUTO` (every word but the last is fuzzy, the last is a prefix) OR'd with a plain fuzzy `match` (a typo in a fully typed last word). `participant` is a term on `roster_ids`; `team_id` is a `terms` filter, or one `term` per team with `team_match=all` (head-to-head); `from`/`to` bound `starts_at`; newest first unless `sort=asc`, with `match_id` as the tie-break. Reads back only the ids (and, with `participant`, the outcome lists); the matches are hydrated from DynamoDB. Offset pagination. |
| `GET /teams/{id}/head-to-head/{other_id}?sport=` (`agon_service/src/team_stats.rs`) | `matches` | One aggregation over confirmed, non-squad matches in the sport with both teams in `team_ids`: a nested aggregation on the first team's side gives W/D/L, its `result.<sport>` scoreline and `stats.<sport>` counters (the same `TeamRecord` as the summary). The meetings themselves are `GET /matches?team_id=<a>&team_id=<b>&team_match=all` |
| `GET /users/{id}/summary?sport=&from=&to=` (`agon_service/src/user_stats.rs`) | `match_stats` | A player's own record per kind (pickup included) and per sport, summed straight off `match_stats` (one row per confirmed match for that player already) — no nested aggregation needed, unlike the team version. With a `sport`, also that sport's own `stats.<sport>.*` counters summed over every kind, and single-match personal bests (top-1 searches defined by each sport in `agon_services_core::sports::<sport>`: e.g. highest score and best spell for cricket, most goals and most goals plus assists for football). Without a `sport` the record, form and next match cover every sport and `stats`/`bests` are empty. `matches` is used only for the next scheduled match |
| `GET /users/search?q=` (`agon_service/src/api/users.rs`) | `users` | The same typo-tolerant prefix query as the match search (`opensearch::text::typo_tolerant_prefix`), over `name` only (never `email`), then profiles hydrated from DynamoDB. One page at the default limit |
| `GET /teams/search?q=&cursor=&limit=` (`agon_service/src/api/teams.rs`) | `teams` | The same typo-tolerant prefix query over `name`, then team rows hydrated from DynamoDB. Offset cursor |
| `GET /admin/users?q=&cursor=&limit=` (`agon_service/src/admin/mod.rs`) | `users` | The same typo-tolerant prefix query over `name`/`email`, or `match_all` for an empty `q`, sorted newest-first |
| `GET /admin/stats` (`agon_service/src/admin/mod.rs`) | `users` | An exact `_count` for the total-users figure |

Only confirmed matches count. Squad games are left out of a team's `record`,
form, last 10 and head-to-head, but count on the leaderboard's `all` scope.
For a player's own summary, squad games keep a real W/D/L (they were
only ever on one of the two sides), but are still kept out of
`record`/form/last10, same convention as the team version. There's no
per-player leaderboard — a leaderboard is inherently team-scoped — and no
personal goals-for/against or clean sheets, since those are side-level, not
individually attributable. The API pod gets
`OPENSEARCH_URL` like the worker.

## Changing the schema

OpenSearch can't change a field's type in place, so every mapping change is a
new index version:

1. Edit the mapping in `schema.rs` and **bump that index's `version`**. Update
   the builder in `docs.rs` to match. Bump it even for a field that's "new,
   nothing's deployed yet" — that's only true for a fresh environment. On
   staging, `tournament_round`/`tournament_slot` were added to `matches`'
   mapping without a version bump; `matches_v1` already existed there from
   before, `ensure_index` never updates an existing index's mapping, and the
   next tournament match indexed hit `strict_dynamic_mapping_exception`.
   `matches` has since moved on to v3 (the per-sport `sides.result`/`sides.stats`
   rework) and `match_stats` to v3 (adding `series_id`, the per-player
   analogue of `tournament_id`, for a future series-scoped slice) — each a
   version bump of its own for the same reason.
2. Deploy the worker. On start it creates `<name>_v<new>` and live changes go
   there. The alias, and so the read endpoints, still point at the old
   version, which stops getting live changes. Reads are stale until step 3
   finishes, so run it straight after the deploy.
3. Run `agon_worker backfill-opensearch --delete-old`. It fills the new
   version, points the alias at it, and deletes the old one.

There's one small race to know about. If a match changes at the exact moment
the backfill rewrites it, the backfill's copy can be a moment stale. The next
change to that match, or a re-run, corrects it.

## Integration tests

```bash
make test-opensearch-local
```

- `opensearch_roundtrip` needs only OpenSearch. It creates prefixed indices,
  writes a friendly and a squad game, runs a leaderboard aggregation and a
  nested team-record aggregation, and cleans up.
- `opensearch_team_stats` needs only OpenSearch. It indexes one team's
  history and runs every `team_stats` read against it: records, recent
  results, next match, leaderboards and head-to-head from both sides.
- `opensearch_dynamodb_sync` also needs DynamoDB Local. It writes a confirmed
  match through the DAO and runs `sync_match` three times: once to index it,
  again after a player leaves (their row must go), and again after the match
  is deleted (all of its documents must go).

Each is skipped without `OPENSEARCH_URL`. The sync test is also skipped
without `AWS_ENDPOINT_URL`, so it never writes to a real table.
