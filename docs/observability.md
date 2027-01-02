# Observability

`agon_service` and `agon_worker` both export OTLP (logs, traces, metrics) via
`agon_services_core::telemetry` to a self-hosted Grafana + Loki/Tempo/Prometheus
stack. Export is off unless `OTEL_EXPORTER_OTLP_ENDPOINT` is set, so local runs
just log JSON to stdout.

Grafana lives at `https://grafana.<baseDomain>` per Pulumi stack (see
`agon_infra/index.ts`'s `grafanaDomain`): staging is
`https://grafana.staging.get-agon.com`, prod is `https://grafana.get-agon.com`.

## Querying staging from a Claude session

A Claude session with a read-only Grafana service account token in
`GRAFANA_TOKEN` (Viewer role) can query logs/metrics/traces directly against
the Grafana HTTP API — no kubectl or AWS access needed.

Datasources on the staging instance (fetch with `GET /api/datasources`,
`Authorization: Bearer $GRAFANA_TOKEN`):

- Loki (uid `P8E80F9AEF21F6940`) — application logs.
- Prometheus (uid `prometheus`) — cluster/k8s metrics (no app-level metrics
  are exported yet).
- Tempo (uid `tempo`) — traces. As of 2026-11-29 the Tempo datasource proxy
  returns a 500 (`plugin.requestFailureError`) for every query, including a
  bare `{}` TraceQL search — worth checking next time traces are needed.
- Alertmanager — alert state.

**Loki labels are not the usual k8s/promtail set.** Logs are shipped straight
from the app via OTLP (not scraped from stdout by a daemonset), so the only
labels are `service_name` (`agon-service` / `agon-worker`), `job`, `exporter`
and `level` (`INFO`/`WARN`/`ERROR` — whatever the app actually logged; nothing
is relabelled). There is no `container`, `pod` or `namespace` label.

**The plain `/loki/api/v1/*` routes under `/api/datasources/proxy/uid/<uid>/`
silently return `{"status":"success"}` with no `data` field** for this
instance — labels, label values and queries all come back empty-but-successful
that way. Use the Grafana-native routes instead, both of which work:

- `GET /api/datasources/uid/<uid>/resources/labels?start=<unix_s>&end=<unix_s>`
  and `.../resources/label/<name>/values?start=...&end=...` for label
  discovery (start/end are required — omitting them also comes back empty).
- `POST /api/ds/query` for actual log/metric queries, e.g.:

  ```json
  {
    "queries": [{
      "refId": "A",
      "datasource": {"uid": "P8E80F9AEF21F6940", "type": "loki"},
      "expr": "{service_name=\"agon-worker\", level=\"WARN\"}",
      "queryType": "range",
      "maxLines": 200
    }],
    "from": "<unix_ms>",
    "to": "<unix_ms>"
  }
  ```

  The response nests lines under
  `results.<refId>.frames[].data.values`, as parallel arrays
  `[labels, Time, Line, tsNs, labelTypes, id]` — zip `Time`/`Line` to read it.

Prometheus: the ordinary `/api/datasources/proxy/uid/prometheus/api/v1/query`
and `query_range` routes work normally (no app metrics, but
`kube_pod_container_status_restarts_total{container="agon-worker"}` etc. are
useful for ruling out crash-looping).

## Querying AWS directly (when given read-only creds)

Grafana alone (Loki/Prometheus/Tempo) couldn't fully diagnose the incident
below — there's no CloudWatch datasource and no app-level SQS metrics
exported, so queue depth, age and the EventBridge Pipe's own state were
invisible from Grafana. James can hand a session read-only AWS credentials
(`AWS_ACCESS_KEY_ID`/`AWS_SECRET_ACCESS_KEY`/`AWS_REGION` for an IAM user
with read-only access) as a faster path than asking him to check the AWS
console himself. With those (`pip install boto3` if it isn't already
available), the useful calls for this worker/queue setup are:

- `boto3.client("pipes").describe_pipe(Name="agon-events-<stack>")` — the
  EventBridge Pipe's `CurrentState`/`StateReason` and its `Source` stream ARN
  (compare against `boto3.client("dynamodb").describe_table(TableName=...)`'s
  `LatestStreamArn` to catch stream-ARN drift after a table recreation).
- `boto3.client("sqs").get_queue_attributes(..., AttributeNames=["All"])` on
  `agon-events-<stack>` and `agon-events-dlq-<stack>` for current depth —
  cheap, but only tells you the state *right now*, not during a past incident.
- `boto3.client("cloudwatch").get_metric_statistics(Namespace="AWS/SQS", ...)`
  for `ApproximateNumberOfMessagesVisible`, `ApproximateAgeOfOldestMessage`,
  `NumberOfMessagesSent/Received/Deleted` with `Dimensions=[{"Name":
  "QueueName", "Value": "agon-events-<stack>"}]` — this is the one that
  actually shows what happened *during* a specific time window, at 1-minute
  granularity. This is how the backlog below was actually found; the DLQ's
  current contents and the Pipe's own state both looked fine in isolation.

## Incident: CI-burst backlog on `agon-events-staging` (2026-11-29)

16 `agon_tests` failures on staging (all 20s `eventually()` timeouts on feed
fan-out, notifications and stat contributions, run #429) turned out not to be
a delivery failure, a crash, or a code bug in the handlers — every one of
those looked healthy. The actual cause, found via the CloudWatch SQS metrics
above for the exact failing window (2026-11-28 19:02–19:09 UTC):
`ApproximateNumberOfMessagesVisible` on `agon-events-staging` climbed to
**1203** and `ApproximateAgeOfOldestMessage` to **127s**, both from 0, while
~150 integration tests fired in quick succession. `agon-worker`'s Deployment
runs a single replica (`agon_infra/index.ts`'s `agon-worker-deployment`,
`replicas: 1`), and its one `Consumer::run` loop can have at most
`batch_size` (10, an SQS hard limit) messages in flight at a time — nowhere
near enough throughput to drain a CI-sized burst inside a 20s test budget,
even though every message was eventually processed successfully (none ended
up in the DLQ; `NumberOfMessagesDeleted` tracked `NumberOfMessagesReceived`
throughout, just minutes behind `NumberOfMessagesSent`).

Fixed by running several `Consumer::run` loops concurrently against the same
queue in-process (`AGON_WORKER_CONCURRENCY`, default 4 — see `main.rs`),
multiplying the in-flight ceiling without needing more replicas. The handlers now run off the `agon-actions` queue, so that is the queue
`AGON_WORKER_CONCURRENCY` parallelises; the events queue, which only fans out,
has a single loop. Also bumped
both consumer loops' received-batch log from `debug` to `info` (invisible at
staging's deployed INFO level otherwise), which is what made it possible to
first rule out "nothing is arriving" before the CloudWatch metrics found the
real shape of the problem.
