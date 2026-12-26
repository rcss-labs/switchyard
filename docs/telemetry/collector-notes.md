# What the collector does with Switchyard's figures

A trial of 2026-12-26 on Linux (amd64, Docker 29.10.2). Everything below was seen there unless it is marked **Not seen** or **Inference**. Outputs are cut to what matters; ages and times differ on every run.

## For the dashboard and the renderer (short)

1. Names and units: the table under "Names". Kept: `_total`, `_seconds`, `_ratio`; dots become `_`, in names and in labels.
2. Start Prometheus with `PROMETHEUS_EXTRA_ARGS=--enable-feature=created-timestamp-zero-ingestion`. Without it `increase()` loses the first value of every series and can miss a restart of Core.
3. With that flag: a total or histogram point carries `startTimeUnixNano` = the moment **that series** first got a value, strictly before `timeUnixNano`. A start older than about 10 minutes gets no zero.
4. A gauge carries **no** `startTimeUnixNano` (with the flag it would get a false 0 sample).
5. A gauge that is no longer sent stays visible for 5 minutes. Send 0 for a state with no agents.
6. A 200 from the collector does not mean that Prometheus stored the data.
7. One image is enough. The fallback (`otel/opentelemetry-collector-contrib` with plain Prometheus and Grafana) is not needed.

## Image, ports, times

    $ curl -s https://api.github.com/repos/grafana/docker-otel-lgtm/releases/latest   # tag_name, published_at
    v0.44.0 2026-12-18T09:03:44Z
    $ curl -s 'https://hub.docker.com/v2/repositories/grafana/otel-lgtm/tags?page_size=10&ordering=last_updated'
    0.44.0 sha256:9fe7517699e00adb1573b52f5c6217813b1360090629e1f115e2d9f5721a53a2

Pinned: `grafana/otel-lgtm:0.44.0@sha256:9fe7517699e00adb1573b52f5c6217813b1360090629e1f115e2d9f5721a53a2`. It holds collector 0.167.0, Prometheus 3.17.0, Grafana 13.4.0, Loki, Tempo and Pyroscope.

    $ docker run -d --name sy-otel-trial --cpus 2 --memory 2g \
        -p 127.0.0.1:3000:3000 -p 127.0.0.1:4318:4318 -p 127.0.0.1:9090:9090 \
        -v sy-otel-data:/data grafana/otel-lgtm:0.44.0@sha256:9fe75…53a2
    $ docker port sy-otel-trial
    3000/tcp -> 127.0.0.1:3000
    4318/tcp -> 127.0.0.1:4318
    9090/tcp -> 127.0.0.1:9090
    $ docker stats --no-stream sy-otel-trial      # a few minutes, almost no data
    CPU 3.27%   MEM 456.8MiB / 2GiB
    $ docker exec sy-otel-trial du -sh /data
    329M

- The image has its own health check (`/otel-lgtm/docker/healthcheck.sh`, every 30 s): Grafana, Loki, Tempo, Prometheus, collector. It was `healthy` 31 s after the start.
- From a post to a query that finds the point, five times: `0.23 0.21 0.21 0.21 0.15` s.
- `run-grafana.sh` has Grafana preinstall a plugin, and `/data/grafana/plugins` held 11 after the start. The first run received 95.8 MB over the network. **Inference:** the first start downloads plugins. **Not seen:** a start without internet.
- **Grafana lets anyone who reaches the port in as Admin, with no login** (`run-grafana.sh`: anonymous, role `Admin`): `GET /api/admin/settings` without credentials answered `200`. Publish on `127.0.0.1` only. (The spec says "Grafana's standard login"; there is none to type.)
- The collector also allows any `http://*` origin on 4318 (`otelcol-config.yaml`, `cors`). **Inference:** a web page in the owner's browser can post figures to it.

## What the collector answers

`curl … http://127.0.0.1:4318/v1/metrics`, `Content-Type: application/json` unless said otherwise.

| Sent | Status | Body |
|---|---|---|
| the sample | 200 `application/json` | `{"partialSuccess":{}}` |
| `{"resourceMetrics":[]}` | 200 | `{"partialSuccess":{}}` |
| `{}`, and with `; charset=utf-8` | 200 | `{"partialSuccess":{}}` |
| an unknown field | 200 | `{"partialSuccess":{}}` |
| `{"resourceMetrics":[` (broken) | 400 | `{"code":3, "message":"ReadObject: expect { or , or } or n, but found \u0000, error found in #10 byte of ...` |
| `{"resourceMetrics":"x"}` | 400 | `{"code":3, "message":"ReadArray: expect [ or , or ] or n, but found \", …` |
| `Content-Type: text/plain` | 415 `text/plain` | `415 unsupported media type, supported: [application/json, application/x-protobuf]` |
| JSON as `application/x-protobuf` | 400 | `unexpected EOF` |
| GET | 405 | `405 method not allowed, supported: [POST]` |
| `/v1/metric`, `/v1/metrics/v1/metrics` | 404 | `404 page not found` |
| a gauge point without a value | 200 | `{"partialSuccess":{}}`, and Prometheus stored **0** |

The body of a 400 quotes a piece of what was sent. **Not seen:** a partial success with a count, 429, `Retry-After`.

### 200 is not "stored"

The collector answers before Prometheus has the data. Points 1 hour old and 1 hour ahead got `200 {"partialSuccess":{}}`; Prometheus never had them, and only the collector's log (`ENABLE_LOGS_OTELCOL=true`) said so:

    error  Exporting failed. Dropping data.  … "responded with HTTP Status Code 400", "dropped_items": 1

The refusal takes the **whole batch**. One request with a current point and a point 1 day old: 200, and a query found neither. In the first run, points posted within the collector's batching time of such an old point were lost with it. Points 9 and 11 minutes old, sent apart, were stored.

So `telemetry.test` and "last answer 200" say only that the collector took the request. A computer whose clock is far off would see 200 and an empty dashboard.

## Names

Each unit was tried on every metric of the table, one `service.instance.id` per unit:

    $ curl -G http://127.0.0.1:9090/api/v1/query --data-urlencode 'query={__name__=~"switchyard.*"}'

| Unit sent | on a gauge | on a sum | on a histogram (before `_bucket`, `_count`, `_sum`) |
|---|---|---|---|
| none, `{token}`, `{agent}`, any `{…}` seen | nothing | `_total` | nothing |
| `1` | `_ratio` | `_total` | nothing |
| `s` | `_seconds` | `_seconds_total` | `_seconds` |
| `USD` | `_USD` | `_USD_total` | `_USD` |

So the unit is part of the name, and a wrong one gives for instance `switchyard_tokens_seconds_total`. With the recommended units:

| Metric | Unit to send | In Prometheus | Labels besides the common ones |
|---|---|---|---|
| `switchyard.agents` | `{agent}` | `switchyard_agents` | `state`, `agent` |
| `switchyard.agent.time` | `s` | `switchyard_agent_time_seconds_total` | `state`, `agent` |
| `switchyard.wait.duration` | `s` | `switchyard_wait_duration_seconds_bucket`, `_count`, `_sum` | `reason`, `agent` |
| `switchyard.turn.duration` | `s` | `switchyard_turn_duration_seconds_bucket`, `_count`, `_sum` | `agent`, `outcome` |
| `switchyard.turn.tool_calls` | `{call}` | `switchyard_turn_tool_calls_bucket`, `_count`, `_sum` | `agent` |
| `switchyard.tool.calls` | `{call}` | `switchyard_tool_calls_total` | `tool`, `failed`, `agent` |
| `switchyard.subagents` | `{subagent}` | `switchyard_subagents_total` | `type`, `agent` |
| `switchyard.tokens` | `{token}` | `switchyard_tokens_total` | `type`, `model`, `agent` |
| `switchyard.cost` | `{USD}` (not `USD`) | `switchyard_cost_total` | `model`, `agent` |
| `switchyard.failures` | `{failure}` | `switchyard_failures_total` | `kind`, `agent` |
| `switchyard.limit.stops` | `{stop}` | `switchyard_limit_stops_total` | `agent` |
| `switchyard.limit.used` | `1` | `switchyard_limit_used_ratio` | `agent`, `window` |

A histogram's buckets have `le` (`"1"`, `"5"`, …). With "names" on, `agent_name`, `repository` and `host` arrived as they were. An attribute `probe.dotted` became the label `probe_dotted`.

The sample as stored:

    switchyard_agent_time_seconds_total{agent="claude", agent_name="example-agent", host="local",
      repository="example-repo", state="working", job="switchyard", instance="0000…",
      service_name="switchyard", service_instance_id="0000…", service_version="0.0.0-example"} 125.5

### Where the resource attributes are

- `service.name` → `job`, and also the label `service_name`.
- `service.instance.id` → `instance`, and also `service_instance_id`.
- `service.version` → the label `service_version` on every series. **Inference:** an update of Switchyard begins new series.
- `os.type` → only on `target_info{job="switchyard", instance="…", os_type="linux", …}`.

(`prometheus.yaml` in the image promotes the three `service.*` attributes and keeps them as identifying.)

## Totals and `increase()`

### Without the flag (the image as it comes)

The start time is ignored.

    # one series: 5 5 5 8 8 8, a minute apart
    increase(probe_first_total[10m])   -> 3.41      # the first 5 is not counted; 3, stretched to the window
    # one sample of 7
    increase(probe_single_total[10m])  -> (nothing)
    # a total that went down: 100 40 45
    increase(probe_down_total[10m])    -> 67.5      resets(...) -> 1
    # Core restarted and the new total is higher: 100 100 | 150 150
    increase(probe_restart_total[10m]) -> 60.2      # really 250; the restart is not noticed

A total that went down is taken (200) and read as a restart: nothing is refused. The result of `increase()` is stretched over the window, so it is not a whole number; round it for counts.

For the dashboard: a new model or tool shows nothing until its second rise, a short-lived series never counts, and a restart can lose counts.

### With `created-timestamp-zero-ingestion`

A second container with `-e PROMETHEUS_EXTRA_ARGS=--enable-feature=created-timestamp-zero-ingestion`. Prometheus logged `Experimental start timestamp zero ingestion enabled` and then stores a 0 at the start time, also for OTLP:

    probe_first_total[10m]    0 5 5 8 8        increase -> 8.84    (8 happened)
    probe_restart_total[10m]  0 100 100 0 150 150   increase -> 276    (250 happened)
    histogram, two points     0 2 2            (the same for buckets and count)

What does not work:

- **Start older than about 10 minutes** (tried 30 minutes and 1 day): the 0 is silently left out, `increase()` gave 0 for a series `6 6`. The points themselves are stored, with no error. So `startTimeUnixNano` = the start of Core helps only series that appear in Core's first minutes. It has to be the time the series appeared.
- **Start equal to the point's time:** no 0.
- **A gauge with a start time gets the 0 too:** `0 3` instead of `3`.
- **Inference:** a series whose first send comes more than 10 minutes after it appeared (the collector was away) still loses its first value.

The flag is called experimental by Prometheus. It was tried with this version only.

## Gauges

`probe_gone`, sent once with a time 2 minutes back, was still answered by an instant query (Prometheus looks back 5 minutes). A point with `flags: 1` (no recorded value) sent apart did end the series: the instant query then gave nothing. It was lost when it shared a batch with a refused point.

## A dashboard file

Two read-only mounts, then a start:

    -v ./switchyard.yaml:/otel-lgtm/grafana/conf/provisioning/dashboards/switchyard.yaml:ro
    -v ./grafana-dashboard.json:/otel-lgtm/switchyard-dashboard.json:ro

    # switchyard.yaml
    apiVersion: 1
    providers:
      - name: "Switchyard"
        type: file
        options:
          path: /otel-lgtm/switchyard-dashboard.json
          foldersFromFilesStructure: false

After the start `GET /api/dashboards/uid/switchyard-probe` gave it with `"provisioned":true`, in the folder `General`, beside the image's three dashboards (which stay). The data source is `{"type":"prometheus","uid":"prometheus"}` and is the default; Loki, Tempo and Pyroscope are there too.

The script can ask for a panel's rows with:

    $ curl -H 'Content-Type: application/json' http://127.0.0.1:3000/api/ds/query -d '{"from":"now-15m","to":"now",
        "queries":[{"refId":"A","datasource":{"uid":"prometheus"},"expr":"probe_g","instant":true}]}'

A query without data is also 200, with `"fields":[]`: check the fields, not the status. **Not seen:** the dashboard in a browser.

## The sample

`sample-request.json` holds made-up data and fixed times that are too old to be stored. Replace them:

    now=$(date +%s)
    sed -e "s/1798286400000000000/$((now-60))000000000/g" -e "s/1798286460000000000/${now}000000000/g" \
      docs/telemetry/sample-request.json |
      curl -sS -w ' %{http_code}\n' -H 'Content-Type: application/json' --data-binary @- http://127.0.0.1:4318/v1/metrics
    {"partialSuccess":{}} 200

It is one resource with every metric of the table. Its gauges carry no start time (point 4). `probe.dotted` is there only to show what a dot becomes. 64-bit numbers are strings; a number written as a number (`"asInt":5`) was taken too.
