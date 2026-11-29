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

## Known gap this surfaced (2026-11-29)

Both consumer loops in `agon_worker` (`consumer.rs`, `asset_consumer.rs`) only
logged a received SQS batch at `debug`, which never reaches Loki in staging
(the deployed level is INFO). That made it impossible to tell, after the
fact, whether the `agon-events-<stack>` queue was even delivering messages
during an incident — the logs looked identical whether the queue was idle or
the EventBridge Pipe feeding it from DynamoDB Streams had stopped delivering.
Bumped both to `info` so a future investigation can distinguish "no messages
arrived" from "messages arrived and were handled silently" directly from
Loki, without needing AWS console/CLI access.
