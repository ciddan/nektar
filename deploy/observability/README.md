# Observability stack: Grafana, VictoriaMetrics, VictoriaLogs and Tempo

Traces, logs and metrics from nektar-server and Loom's server, in Grafana. Both servers push
OTLP over HTTP straight to the stores, with no collector in between. Meant for the NUC's
docker compose, on the LAN only.

| Service         | Image                                       | Keeps   | Memory limit | At idle    |
| --------------- | ------------------------------------------- | ------- | ------------ | ---------- |
| Grafana         | `grafana/grafana:13.3.3`                    | —       | 512 MB       | 230–305 MB |
| VictoriaMetrics | `victoriametrics/victoria-metrics:v1.158.0` | metrics | 384 MB       | 8–75 MB    |
| VictoriaLogs    | `victoriametrics/victoria-logs:v1.56.0`     | logs    | 384 MB       | 4–8 MB     |
| Tempo           | `grafana/tempo:3.1.2` (single binary)       | traces  | 512 MB       | 28–53 MB   |

At idle, measured on the laptop a few minutes after a start: the lower figures with no data, the
higher ones after some test traffic. About 350 MB in all. Tempo's metrics-generator (the service
graph) is about 8 MB of Tempo's share, and grows with the number of span names and services.

## Run it on the NUC

```sh
cd deploy/observability
cp .env.example .env
$EDITOR .env          # LAN_ADDR, DATA_DIR and GRAFANA_ADMIN_PASSWORD are required
docker compose up -d
```

The first start needs the Internet: Grafana installs the VictoriaLogs data source plugin
(`victoriametrics-logs-datasource` 0.36.1) into `DATA_DIR/grafana/plugins`. A short-lived
`init` container makes the data folders and gives Grafana's and Tempo's to the users they run as.

Open Grafana at `http://LAN_ADDR:3000` and sign in as `admin`. The data sources are provisioned, and
dashboards go in a folder called Nektar.

Tempo logs `error calling scheduler … no jobs found` about every 15 seconds when it has nothing to
compact. That's normal in single-binary mode.

To update, change the image tags in `docker-compose.yml` and run `docker compose up -d` again.
To stop, `docker compose down`. The data stays in `DATA_DIR`.

## Ports

Each port is published on `LAN_ADDR` only, never on every address. Compose won't start
without `LAN_ADDR`.

| Port | What                                                                      |
| ---- | ------------------------------------------------------------------------- |
| 3000 | Grafana                                                                   |
| 8428 | VictoriaMetrics: OTLP metrics in at `/opentelemetry/v1/metrics`; UI `/vmui` |
| 9428 | VictoriaLogs: OTLP logs in at `/insert/opentelemetry/v1/logs`; UI `/select/vmui` |
| 4318 | Tempo: OTLP traces in at `/v1/traces`                                     |

Tempo's query API (3200) stays on the compose network: only Grafana reads it.

**The servers must send OTLP as protobuf** (`http/protobuf`). VictoriaMetrics and VictoriaLogs
refuse OTLP JSON with a 400. Only Tempo takes both.

So a server's settings are, for a NUC at 192.168.1.10:

- traces: `http://192.168.1.10:4318/v1/traces`
- metrics: `http://192.168.1.10:8428/opentelemetry/v1/metrics`
- logs: `http://192.168.1.10:9428/insert/opentelemetry/v1/logs`

The OTLP ports have no auth: anyone on the LAN can write to them. The stores' own UIs on 8428
and 9428 can be read from the LAN too.

## `.env`

| Key                      | Default                      | What                                               |
| ------------------------ | ---------------------------- | -------------------------------------------------- |
| `LAN_ADDR`               | required                     | the NUC's LAN address, where the ports are published |
| `DATA_DIR`               | required                     | where all the data goes                            |
| `GRAFANA_ADMIN_PASSWORD` | required                     | `admin`'s password, used when Grafana first makes its database |
| `GRAFANA_ROOT_URL`       | `http://LAN_ADDR:GRAFANA_PORT/` | Grafana's address as people open it             |
| `GRAFANA_PORT`           | 3000                         |                                                    |
| `METRICS_PORT`           | 8428                         |                                                    |
| `LOGS_PORT`              | 9428                         |                                                    |
| `TRACES_PORT`            | 4318                         |                                                    |
| `METRICS_RETENTION`      | 30d                          | metrics older than this are deleted                |
| `METRICS_MIN_FREE_DISK`  | 5GiB                         | VictoriaMetrics stops taking metrics below this much free disk |
| `LOGS_RETENTION`         | 30d                          | logs older than this are deleted                   |
| `LOGS_MAX_DISK`          | 20GiB                        | past this, VictoriaLogs drops the oldest days      |

`GRAFANA_ADMIN_PASSWORD` is read only on the first start. After that, change the password in
Grafana, or with `docker compose exec grafana grafana cli admin reset-admin-password`.

## Where the data goes

All of it is under `DATA_DIR`, which belongs on the internal NVMe, not the USB drives:

```
DATA_DIR/
  grafana/            Grafana's database (users, settings) and its plugins
  victoria-metrics/
  victoria-logs/
  tempo/              blocks, WAL, and the metrics-generator's WAL
```

Retention:

- **Metrics:** 30 days. VictoriaMetrics has no size cap. It deletes a whole month's partition
  once it's past the retention, so up to about two months can be on disk. Below
  `METRICS_MIN_FREE_DISK` of free disk, it stops taking new metrics.
- **Logs:** 30 days, and at most `LOGS_MAX_DISK`. Past that, the oldest days go first.
- **Traces:** 7 days (`block_retention` in `tempo.yaml`). Tempo has no size cap, so its size
  follows the traffic.

For one user these sizes are small. Check them with `du -sh DATA_DIR/*`.

## How the signals link

The data sources are provisioned in `grafana/provisioning/datasources/`:

- **Trace → logs:** a trace's (or a span's) **Related logs** opens VictoriaLogs with
  `trace_id:="<trace id>"`, from every service, a minute either side of the span.
- **Log → trace:** a log line's `trace_id` field has a **View trace** link to Tempo.
- **Log levels** come from OTel's `severity_number`.
- **Service graph:** Tempo's metrics-generator writes `traces_service_graph_*` and
  `traces_spanmetrics_*` into VictoriaMetrics, so Tempo's Service Graph tab draws Loom →
  Nektar, and "user" → Nektar for Nektar's own page. llama.cpp and ComfyUI send no spans, so
  they aren't on it.
- **Metrics → traces** can't use exemplars, since VictoriaMetrics doesn't store them. The
  dashboard's panels link to Tempo's search for the same time window instead (below).

VictoriaMetrics is set to name OTLP metrics the Prometheus way
(`-opentelemetry.usePrometheusNaming`): `nektar.turn.duration` in seconds arrives as
`nektar_turn_duration_seconds_bucket`, `_sum` and `_count`. Resource attributes become labels,
such as `service_name` and `host_name`.

## Dashboards

`grafana/provisioning/dashboards/` holds the dashboards as JSON, shown in Grafana's Nektar folder.
Grafana reads the folder again every minute. The dashboards can't be saved from Grafana: change
the JSON.

**Nektar and Loom** (`nektar-loom.json`) reads the names listed in the plan's Progress section
and in Nektar's `docs/observability.md`. Its filters at the top:

- **Service**, **Model** and **App** filter the panels that carry that label. The model and the
  app filter only Nektar's panels; the logs follow only the service.
- **Trace filter** is a TraceQL span filter for the Slowest traces table. The metric panels'
  links set it.

The rows:

- **Overview:** Nektar's requests by route, turns per minute (both servers), the error rate,
  time to the first token, turn duration, tokens per second and per minute, Loom's queue, its
  job wait, its jobs and preemptions, Nektar's queued messages and Loom's calls to Nektar.
- **Models:** loads by reason, load time, the loaded model, and GPU hand-overs with their time.
- **Pictures:** Nektar's picture runs, ComfyUI's queue wait and run time by workflow, Loom's
  pictures, failures, and Loom's LoRA picks.
- **Tools and sandbox:** tool calls and time by tool, sandbox runs and time, limits hit.
- **Traces:** the slowest traces in the time range that match the trace filter, and the service
  graph.
- **Logs:** warnings and errors, then every line, newest first. A line's **View trace** opens
  its trace.

**Metric → trace.** Click a point or a bar to pin its tooltip. It has two links:

- **Slowest traces for this** opens this dashboard's Slowest traces table, slowest first, for
  the same time range and filters, with the trace filter set to what the panel shows (a route,
  a model, a workflow, a tool, a priority).
- **Search these traces in Explore** opens the same search in Explore, in a new tab.

Quantiles (p50, p95) need two samples of a histogram in their window. The first run after a
server starts doesn't show in them, though it shows in the counts.
