# Measuring MusicBrainz client behaviour

Start with the exact same input for each revision. Run from the workspace
root. Use a fresh output directory for each command. By default each
campaign gets a timestamped directory under `target/stress/`.

```sh
cargo xtask stress --help
cargo xtask stress simulate --all --requests 100
cargo xtask stress simulate --scenario retry-after --requests 100 --concurrency 4
cargo xtask stress simulate --scenario shared-ip --duration 24h --seed 42
cargo xtask stress compare --scenario unstable --strategies current,aimd,hybrid \
  --intervals 1100,1250,1500,2000 --requests 1000 --out target/stress/trial
cargo xtask stress report target/stress/trial
cargo xtask stress local --transport all --concurrency 10 --requests 100
cargo xtask stress local --transport reqwest --scenario cancellation --concurrency 5
cargo test --all-features --test cross_process three_processes_share_the_rate
```

## Load and time

Each worker has a client and starts another call after the last one finishes.
All workers in a run share one origin. Set `--concurrency` from 1 to 100.
A worker stops on an immediate refusal without dispatch to avoid spinning.
The burst scenario defaults to 100 workers. The last command exercises three
coordinated processes against a local server in a separate integration test.

Durations take ms (default), s, m or h. The first limit reached wins.
Simulation defaults to 1,000 calls or 24 virtual hours. Setting just
`--duration` raises the call limit to one million. Local mode defaults to
50 calls per transport at 20 ms spacing. Runs keep their events in memory
until completion. Prefer shorter runs when comparing many configurations.

## Scenarios

The server models are hypotheses. They do not predict the real service.

| Scenario | Model |
|---|---|
| nominal, burst | Successful responses after 50–149 ms |
| strict-rate | Reject within one second of the last accepted start |
| shared-ip | Another client occupies one second every 3.7 seconds |
| random-refusals | Seeded 503 responses, `--refusal-percent` defaults to 10 |
| temporary-ban, recovery | Refuse for `--ban` (default 60 s) starting at 5 s or immediately |
| overloaded | Increasing latency, then refusals in the last quarter of each minute |
| unstable | Refuse for the final 30 s of each 90 s cycle |
| slow-server | Responses after 2–30 seconds |
| global-refusal | Every twelfth attempt starting with the first returns 503 with global scope and a one-second Retry-After |
| retry-after | Every twelfth attempt starting with the first returns 429 with 5, 15 or 30 seconds |
| search-overload | Reject searches for the first 20 s each minute, keep lookups available |
| gateway, disconnect, timeout | Every fifth attempt starting with the first gets a 502/504, disconnect or 31 s delay |
| cancellation | Cancel alternate async calls after 10 ms, including queued calls |

Local mode uses real time and the production transports. The server closes
connections after each response. Scheduler timing and retry jitter vary.
Simulation uses the async client, a paused Tokio clock, synthetic raw
responses and zero retry jitter for reproducibility. Timeouts still apply.
The same seed selects the same delays by attempt number. Scheduling and the
number of attempts can change with the strategy.

## Controllers

`current` runs the production limiter. Alternatives replace it in simulation
only, using a FIFO gate in front of the simulated server. Refusals can be
retried across batches until the overall deadline. The gate cannot predict
a missed deadline as early as the core. Compare completed calls, failures
and tail latency together. A low P95 can hide rare long waits.

* `fixed` keeps a constant interval and honours server pauses.
* `adaptive-conservative` multiplies the interval on refusal and halves it
  after enough successes or a quiet period.
* `aimd` adds 0.05 requests per second on recovery.
* `latency-aware` also backs off at two seconds of server latency.
* `circuit-breaker` pauses after consecutive refusals.
* `hybrid` combines latency feedback, the breaker and additive recovery.

Use `--intervals` for a sweep. Alternative controller settings include
`--factor 2 --recover-after 10 --quiet 30s --threshold 3 --cap 10s --jitter 0ms`.
The quiet period also controls breaker pauses (at most ten minutes).
`--in-flight` limits concurrent simulated transport operations (default 100).
Production defaults remain unchanged by experimental options.

## Reading the results

Open `report.html` offline, select a row and change the chart metric.
Timelines sample up to 3,000 calls. The histogram and throughput use all
calls. The final minute can be partial. `summary.csv` compares runs.
The HTTP success rate divides 2xx responses by all received HTTP responses.
The application success rate divides successful logical calls by all calls,
including deadlines, cancellations and transport failures. A missing denominator
produces a null rate. Transport failures are counted separately. The optional
attempt detail records typed causes such as an unexpected EOF, timeout phase
or OS error code without storing raw exception messages.

Each numbered directory contains `config.json`, `summary.json` and
`events.jsonl`. Each JSON line records a logical call with all its attempts
in order. All timestamps are milliseconds from the run start. Subtract
`start` from the first `at` for initial waiting. Subtract each attempt end
(`at + ms`) from the next start for retry and queue delays. Outside-HTTP time
also includes scheduling overhead. The raw endpoint skips model decoding.

`early` counts starts before a prior numeric Retry-After expired on 429/503.
HTTP dates are left in the event stream. Queue, recovery and saturation
statistics are sampled at call completion and can miss transitions during
retries. Use the application's pipeline and throttle tracing for exact
transition ordering. A refusal alone does not establish an IP ban.
The report stores status, transport error kind, zone and retry headers,
without request URLs, response bodies or tokens.

## Optional public observation

Only `live` in this tool contacts MusicBrainz. Check the
[service's rate limits](https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting)
and other users of the same public IP first. Run one campaign at a time.
Allow the service to recover between runs. Prefer tracing existing traffic
when investigating a busy application.

```sh
cargo xtask stress live --interval 2s --duration 1m --max-requests 20
```

This serial, read-only mode rotates three artist lookups with the project
User-Agent. Defaults match the command above. Hard limits are 1,000 HTTP
attempts including retries, one hour and a minimum interval of 1,100 ms.
The client handles global refusals with its own progressive waits. The
harness adds no sleep. Each call retains its 120-second deadline or the
remaining window, whichever is shorter. A terminal failure ends that
window. The next hourly window still runs after an ordinary network failure
or HTTP error. IP and User-Agent refusals, server delays over 60 seconds,
TLS failures and HTTP 401 or 403 stop the whole calibration.
Attempts and decisions go to stderr. No public traffic runs in CI.

## Balanced calibration schedules

Use `cargo xtask stress simulate --threshold-study --seed 42` to rehearse
the short schedule offline. The explicit public command is
`cargo xtask stress live --threshold-study --seed 42`.

The short study runs three blocks of six five-minute windows. Each block
contains 1,100, 1,600, 1,800, 2,000, 2,200 and 2,500 ms once in shuffled
order. Each window allows up to 275 physical attempts. There is at least
one minute of rest between windows. Allow about 107 minutes in total.
Three blocks support an exploratory comparison. They cannot establish
how the service behaves at all times of day.

For a day-long study, use `simulate --calibrate` or `live --calibrate`.
Six shuffled blocks each include 1,100, 1,250, 1,500 and 2,000 ms.
A window starts every hour, for ten minutes or 550 attempts. Windows
missed by more than five minutes are skipped.

Both commands accept an optional seed (default 42), save the full plan
in `schedule.json` before dispatch, and run each window in a separate
process. This isolates the client limiter, not the server or the IP.
Keep the machine awake. Refusals never change the planned intervals.
Live reports are refreshed after each window. Check the sample sizes,
actual durations, failed windows and time of day before comparing rates.
