# Citadel tests

Use this guide to choose checks and prepare safe fixtures. Individual assertions
and regression cases live beside their test suites; this file is not a test-result
log. Setup is in [Development](../docs/DEVELOPMENT.md), design rules in
[Architecture](../docs/ARCHITECTURE.md), and CI coverage in [CI](../docs/CI.md).
All commands below run from the repository root.

## Isolation first

- Integration tests must use disposable databases and Docker resources. Never
  point a harness at a personal, demo, shared or production installation.
- `SQLX_OFFLINE=true` selects checked-in compile-time metadata; it does **not**
  isolate runtime database access. Cargo `--offline` is a separate dependency flag.
- Opt-in tests use `--ignored`; inspect the suite's fixture requirements before
  running them. Run database tests serially with `--test-threads=1`, and use a fresh
  database per suite unless its fixture explicitly creates isolated children.
- Recovery/restore tests need distinct disposable source and target databases.
  Preserve real application volumes, credentials and migration history.
- Keep credentials, captures and operational journals outside the repository.
  Cleanup must target only the harness's own resources. Privileged Docker-in-Docker
  fixtures isolate test daemons but still require a trusted test host.

## Fast checks

For a focused Rust change, select the crate/module/test target rather than running
all external-service fixtures:

```bash
cargo fmt --all -- --check
SQLX_OFFLINE=true cargo test --locked -p citadel-platforms --lib
# Replace the crate and filter with the area being changed.
SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --lib persistence::postgres::platforms
bash test/scripts/test-dev.sh
```

For broader Rust changes, use the workspace check/Clippy/test commands in
[Development](../docs/DEVELOPMENT.md#checks). Ordinary `cargo test` does not run
ignored integration tests and does not prove real Docker or database behavior.

## Source ownership and contracts

Run these when changing module ownership, dependencies or resource wiring:

```bash
bash test/scripts/check-source-ownership.sh
SQLX_OFFLINE=true cargo test --locked -p citadel-server --test resource_structure --test resource_architecture --test workload_architecture --test multi_resource_architecture
SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --test architecture
npm --prefix src/frontend run test:run -- src/test/architecture.test.ts
```

For API changes, complete [generation and verification](../docs/DEVELOPMENT.md#api-changes)
**before** frontend tests, lint or type checks. `api:verify` temporarily rewrites
outputs; do not run checks concurrently with it. Rust owns schemas and generated
TypeScript resources. Agent/Docker contract changes also require their generated
contract tests and Direct/Edge mappings; see [Agent protocol](../docs/agent-protocol.md).

## Choose a suite

These are entry points, not an exhaustive list. Integration targets use
`cargo test --locked -p <crate> --test <target>`; append `-- --list` to discover
cases, or a case/module filter to run a focused subset. Inspect the target's helper
modules for required fixtures and explicit opt-ins.

| Area | Primary test targets / location |
| --- | --- |
| Identity, roles and authorization | Adapters: `identity_access`, `authorized_read`, `authorization_cache`, `secret_use_authorization`; Server: `users_http`, `roles_http`, `mfa_http`, `service_accounts_http` |
| Instance configuration and job diagnostics | Server: `configuration`, `mfa_http`, Jobs/realtime unit tests; Adapters: `job_history_persistence` (fresh statistics fixture; retention, compaction and seven-day workload audit); database migration parity |
| Platform inventory, health and reads | Adapters: `platform_inventory_persistence`, `container_inspection`; Server: `platforms_http`, `platform_creation_http` |
| Statistics, retention and query work | Adapters: `stats_batch_persistence`, `maintenance_retention`, `connection_pool`, `idle_worker_queries` |
| Credential sharing, rotation and attachment races | Adapters `credential_lifecycle` with Git and a loopback HTTP fixture |
| Resource metadata | Adapters: `resource_metadata_persistence`; Server: `resources_http`, `registries_http` |
| Deployments, Stacks and Swarm | Adapters: `deployment_persistence`, `deployment_apply_persistence`, `stack_persistence`, `swarm_service_persistence`; Server: `deployments_http`, `stacks_http`, `swarm_services_http` |
| Builds, Backups, Restores and Scripts | Adapters: `build_execution`, `backup_execution`, `script_execution`, `git_repository_execution`; Server: `execution_resources_http`, `script_http_execution` |
| Runtime and transport | `citadel-docker`: `docker_transport`; Adapters: `agent_transport`, `edge_transport`, `daemon_event_compatibility`, `swarm_inventory_transport` |
| Resource schedules | Server coordinator tests in `workers::schedules`, PostgreSQL admission tests in `resource_schedules`, and the Instance `schedules.test.tsx` suite |
| Updates and recovery | `citadel-updates` unit tests; Adapters: `instance_update_journal`, `instance_updates`, `update_preflight`, `agent_updates`; Server: `update_release_cli`, `bootstrap_process` |
| Schema and migration parity | `citadel-database`: `migrations`; [parity cases](../src/infrastructure/database/tests/parity/) |
| Frontend | Tests beside the affected feature/shared component; [architecture test](../src/frontend/src/test/architecture.test.ts) |

Browse [adapter tests](../src/infrastructure/adapters/tests/),
[Server tests](../src/server/tests/) and [harness scripts](scripts/) for additional
acceptance suites. Feature unit tests live with their service implementations.
Use real-runtime acceptance when mocks cannot establish cancellation, cleanup,
transport or durable recovery behavior.

## Test fixture settings

Use a disposable PostgreSQL 19.x server and PG19 client tools. Set only the variables needed
by the selected suite, pointing to **disposable** databases. The negative
startup test uses a separate, empty older-major database via `CITADEL_UNSUPPORTED_DATABASE_URL`.

| Fixture | Variable |
| --- | --- |
| Authorized reads | `CITADEL_AUTHORIZED_READ_DATABASE_URL` |
| Identity/access | `CITADEL_IDENTITY_DATABASE_URL` |
| Platform inventory/HTTP | `CITADEL_PLATFORM_DATABASE_URL` |
| Resource metadata | `CITADEL_METADATA_DATABASE_URL` |
| Registry HTTP | `CITADEL_REGISTRIES_DATABASE_URL` |
| Credential lifecycle | `CITADEL_CREDENTIALS_DATABASE_URL` with a disposable database name starting with `citadel_credentials_` |
| Deployment/Stack/Swarm persistence | `CITADEL_WORKLOAD_DATABASE_URL` |
| Build/Backup/Restore/Script/Alert execution | `CITADEL_EXECUTION_DATABASE_URL` |
| Statistics | `CITADEL_STATISTICS_DATABASE_URL` |
| Migration parity and bootstrap | `CITADEL_TEST_DATABASE_URL` |
| Instance update state/preflight | `CITADEL_UPDATE_TEST_DATABASE_URL` |
| Agent job acceptance | `CITADEL_AGENT_TEST_DATABASE_URL` |
| Token safety | `CITADEL_TOKEN_SAFETY_DATABASE_URL` |
| Checkpoint restore source / target | `CITADEL_CHECKPOINT_DATABASE_URL` / `CITADEL_CHECKPOINT_TARGET_DATABASE_URL` |

The seven-day `job_history_persistence` audit requires a disposable PostgreSQL
server started with `-c shared_preload_libraries=pg_stat_statements` and permission
to create that extension. Run this fixture serially; it resets statement statistics.

System recovery, Platform HTTP, migration/bootstrap and statistics cases that create child
databases need `CREATE DATABASE` permission on a disposable PostgreSQL server.
Update/checkpoint database names must start with `citadel_update_test_` where
required by their safety guards. Checkpoint creation uses
`CITADEL_UPDATE_TEST_DATABASE_URL` as its source; standalone recovery uses
`CITADEL_CHECKPOINT_DATABASE_URL`. Set `CITADEL_PG_DUMP` and `CITADEL_PG_RESTORE`
to compatible PostgreSQL executables for real checkpoint tests.

For the opt-in PostgreSQL TLS test, use a fresh PostgreSQL 19 database named
`citadel_tls_test_*` on loopback. Use a private CA to issue a server certificate
for DNS `localhost` only (no IP SAN). Require a client certificate for TCP connections
and reject plaintext. Keep the test CA outside the system trust store. Use a
clean client environment without other PostgreSQL credentials or certificates.
Set `CITADEL_POSTGRES_TLS_DATABASE_URL` with host `localhost`, `sslmode=verify-full`
and absolute `sslrootcert`, `sslcert` and `sslkey` paths. Set `CITADEL_PG_DUMP` and
`CITADEL_PG_RESTORE` to PG19 executables. The test applies migrations, checks
the pool and listener, then exercises the tools with a disposable archive.
It checks the same trusted certificate against an IP address absent from its
SANs. Only `verify-ca` should accept that mismatch. The TLS fixtures run with
`PGSSLMODE`, `PGSSLROOTCERT`, `PGSSLCERT` and `PGSSLKEY` cleared.

```bash
SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --lib postgres_tls_verifies -- --ignored --test-threads=1
```

For the compatibility check, use a second disposable fixture with the same
TLS requirements and an additional password-authenticated `hostnossl` rule.
The test clears the URL query to exercise Core's previous plaintext default,
then verifies that an explicit `sslmode=require` fails without the client certificate.

```bash
SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --lib postgres_tls_keeps_unconfigured -- --ignored --test-threads=1
```

Example after provisioning the appropriate fresh fixture and exporting its URL:

```bash
SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --test stats_batch_persistence -- --ignored --test-threads=1
# Use a separate migration fixture for this command:
SQLX_OFFLINE=true cargo test --locked -p citadel-database --test migrations -- --ignored --test-threads=1
```

Confirm that the intended cases actually ran; a missing fixture must not be
mistaken for successful database validation. Existing `Test-*.ps1` harnesses
provision subsystem fixtures and export their variables; read the selected
script's parameters rather than borrowing an installation's connection string.

## Statistics and performance checks

Use [stats_batch_persistence](../src/infrastructure/adapters/tests/stats_batch_persistence/)
for storage, compaction, range correctness and query plans. Its `history_plans`,
`query_efficiency` and storage cases exercise raw, summarized and mixed windows,
partial boundaries, resets/nulls, removed sources, pending alerts and maintenance
rollback. The migration parity suite verifies fresh and upgraded schemas.

For health/inventory, use `platform_inventory_persistence` and `platforms_http`.
For collector payloads, use Docker `docker_transport` and Agent collection tests.
Reduced collector responses must not break full inspection consumers. Pool and
idle-worker suites cover recurring connection/claim overhead separately from
history queries.

Measure realistic small installations first. Cover every supported time preset
and arbitrary boundaries, both custom and generic plans, and production query
settings. Record examined rows/buffers, temporary writes, WAL, elapsed time and
result equivalence as relevant; keep hardware-specific timings out of correctness
assertions. Bounded work and correct results matter more than one warm-cache run.
Distinguish PostgreSQL allocations from filesystem cache when interpreting memory.

Run load probes and `EXPLAIN ANALYZE` experiments on disposable fixtures, not a
live demo. Keep before/after captures outside the checkout and summarize findings
in the change review, rather than appending benchmark histories here.

### Core HTTP and realtime measurements

On Linux with local Docker, Node 24+ and the system CA bundle at
`/etc/ssl/certs/ca-certificates.crt`, run the same fixture against each
release executable. Save the binaries and output outside the checkout.

```bash
SQLX_OFFLINE=true cargo build --locked --release -p citadel-server
node test/performance/measure-core.mjs target/release/citadel-server > "$RESULTS"
```

The fixture starts temporary Core and PostgreSQL 19 containers, publishes
the API on a random loopback port and initializes a fresh administrator.
Core has no Docker socket or registered Platforms. The fixture measures
30 seconds of idle activity, then 48 sequential authenticated reads per
catalog across 13 endpoints. The disposable Core allows 1,200 requests per
minute to keep rate limiting out of the samples. The fixture creates 24
anonymous registry records alongside the default registry. One and then
eight WebSocket clients join the same catalog as the same actor. Each of 12 renames waits for the changed row on every
socket. The initial snapshots are measured separately.

The JSON reports Core CPU from Linux process ticks, wall time, registry
event counts and JSON payload bytes, and per-statement PostgreSQL calls,
rows, planning and execution time. Background work can overlap each phase.
Statement counts include transaction control. The fixture excludes TLS,
external registry requests, real workload execution and UI rendering.
Compare repeated runs on an otherwise idle host before drawing latency
conclusions.

## Docker and Agent tests

### Host Stack source checks

Run [test-host-stack-source.sh](scripts/test-host-stack-source.sh) as an
unprivileged Linux user with user and mount namespaces, Docker Engine,
Docker CLI 29.9.2, Compose 5.6.1, `systemd-socket-activate`, Python 3 and a
fresh PostgreSQL 19 database. If another Compose version is installed at
`/usr/libexec/docker/cli-plugins/docker-compose`, set `CITADEL_TEST_COMPOSE_PLUGIN`
to the absolute path of a trusted 5.6.1 executable. The fixture mounts it
only inside the test namespace. It checks for 5.6.1 before starting Docker
because the model comparisons require that version. Set `CITADEL_WORKLOAD_DATABASE_URL`
to a Unix socket outside `/run` and `/srv`. The runner creates a private network,
PID and mount namespace, a temporary source tree and an empty disposable
daemon. It runs once with Docker opening its own socket and once with a
listener inherited from a separate process. It exercises Local discovery,
source capture, native mount parsing, a labeled volume conflict and a wrong
target. Nested files test both the first file's parent and an explicit
project root against native Compose. The runner compares the
configuration and service hashes for default, read-only and explicit writable
short binds against the long-form creation settings. The fixture checks
missing and substituted data, a nested mount and a same-target override.
It never uses the current Docker context. Teardown discards the namespace and its temp files.

For the rootless source case run `bash test/scripts/test-host-stack-source.sh --rootless`
with another disposable database. Install RootlessKit, `newuidmap` and
`newgidmap` and allocate subordinate user and group IDs for the test user.
Use a private `XDG_RUNTIME_DIR` outside `/run` and `/srv` so the RootlessKit
control socket remains accessible when the test mounts its own runtime
directory. This runs the reader and Docker in the same RootlessKit mount
namespace, checks the Engine's reported rootless security option and fails
if the fixture cannot start.

To test deployment with rootless Docker, also set
`CITADEL_HOST_ROOTLESS_TOOLS` to a trusted directory containing
`rootlesskit`, `newuidmap` and `newgidmap` before running the guest
preparation below. Install their runtime libraries on the runner.
Run `bash test/scripts/test-host-stack-source.sh --rootless-journey`
with that guest. It allocates subordinate IDs and sets permissions on
the helpers only inside the VM. It runs Core beside a rootless Engine,
checks the Engine security options, denies an unprivileged user a bind
deployment, verifies a first deployment and Strict admission, and
repeats the deployment without replacing either container. This focused
check runs separately from the four complete journeys.

The Docker-free tests in `host_mounts` and `stacks::host_sources` cover
creation semantics, invalid plans, source confinement, metadata-only checks
and changes to the approved graph.
The Local reader test does not qualify deployment round trips or Agent support.

The [Host acceptance matrix](host-compose-acceptance.md) distinguishes
executor checks from installed journeys. The
[guest case](scripts/host-stack-guest.sh) runs only under PID 1 in an
empty, networkless Linux initramfs with no persistent disks. Its throwaway
Engine uses a Unix socket. It imports the guest's static BusyBox image
and a private test image built from `/work`. Supply the compiled
`citadel-docker --test host_executor` as `/work/bin/host_executor`,
its runtime libraries, a CA bundle and the system Compose plugin. The
guest requires Docker CLI 29.9.2, Compose 5.6.1 and a disposable guest
marker in `/run`. It checks actual Engine IDs, timestamps, writable bind
data and volume continuity before shutdown. Never run this script on a
workstation or a persistent server.

For the installed journeys, prepare a trusted, disposable x86_64 Linux
initramfs with a static BusyBox, matching Docker Engine, runc, containerd,
CLI 29.9.2, Compose 5.6.1, docker-registry and PostgreSQL 19 server and client tools.
Include gosu, jq, curl, OpenSSL, the postgres user, a CA bundle and the
runtime libraries for the tools and built binaries. Supply cgroup v2,
veth, bridge and OverlayFS support, and the matching e1000 module as /net.ko.
Provide /overlay.ko if OverlayFS is modular. The final images use overlay2
in guest memory so the Engine can load all layers without duplicating
the complete root filesystem for each layer.
The runner overlays PID 1 and starts fresh guests without shared disks.
The browser guest has one ephemeral loopback forward with outbound routing
disabled. Install QEMU with KVM, cpio, jq, binutils, certutil, frontend
dependencies and the Chromium build used by test/e2e on the runner.

The helper below prepares this fixture on a trusted Ubuntu x86_64 runner.
It needs readelf, ldconfig, modinfo and the decompressor for the matching
kernel modules. Use an extracted PostgreSQL 19 Alpine image from the
Dockerfile, extracted Docker CLI and Compose packages in the distribution
layout and the Docker distribution registry binary. Install static BusyBox,
Engine, containerd, runc, curl, OpenSSL and jq under /usr/bin on the runner.
The helper writes a new directory. It does not connect to a daemon.
Set CITADEL_HOST_GUEST_KERNEL to the trusted kernel image. Supply
CITADEL_HOST_MODULE_RELEASE when it differs from the running kernel.

```bash
export CITADEL_HOST_GUEST_ROOT="$work/guest"
export CITADEL_HOST_PG_ROOT="$work/postgres"
export CITADEL_HOST_CLI_ROOT="$work/docker-packages"
export CITADEL_HOST_REGISTRY="$work/registry/usr/bin/docker-registry"
export CITADEL_HOST_GUEST_KERNEL="$work/boot/vmlinuz-$(uname -r)"
bash test/scripts/prepare-host-stack-guest.sh
bash test/scripts/test-host-stack-source.sh --probes
```

The probes build the executor integration test from this checkout and run
one native and nineteen packaged checks in a separate guest. The fixture
checks multiple configured directories, read-only defaults, writable disk
projections, alias rejection and Apply and rollback with home directory
data mounts. It also checks discovery
with the plugin removed, live nested mounts, disk loss behind a private bind
and a competing system workload. The full suite includes these
checks, four HTTP journeys, four CLI fixtures in each journey and four
browser journeys. In each guest, the CLI fixtures use the Docker library's
offline preparation code on the original project files, under the executor's
UID. They compare the private rendered JSON, model digest and every service
hash with an independent native invocation. The live executor separately
verifies identity and mounts during import and Apply. The
[review cases](scripts/host-stack-review.sh) use a disposable PostgreSQL
sequence to pause permit delivery and settlement. They replace real
containers under Strict and Automatic, wait for the conflicting inventory,
then release the transaction or force a transient storage failure. No
test hook is installed in the product. Mixed managed and Host actions
must fail without writes.
The offline fixture replaces all containers and the default network during
a real Core or Agent disconnect. The same names and retained data cannot
restore membership. Failure to find a required result fails the suite.
The default runs one guest at a time. On a runner with enough memory
for two 12 GiB guests, set `CITADEL_HOST_GUEST_JOBS=2` to run paired
HTTP guests. Browser sessions always run sequentially. The profile fixtures
keep an actual `.env` in place, compare Default and None and confirm that
the original CLI preserves the IDs. The browser stops one worker through
the Platform after detaching, then imports the running and stopped set and
verifies the same IDs and states.

Use an isolated build daemon and
the reviewed checkout to create the two final images.
Save these archives outside the repository. Never deploy them.

```bash
docker build -t citadel-host-core:1 .
docker build -f Dockerfile.agent -t citadel-host-agent:1 .
docker save citadel-host-core:1 | gzip > "$CITADEL_HOST_CORE_ARCHIVE"
docker save citadel-host-agent:1 | gzip > "$CITADEL_HOST_AGENT_ARCHIVE"
bash test/scripts/test-host-stack-source.sh --full
```

Export both archive paths before building. The full run requires both and
checks the shipped entrypoints. Use `--binaries` for component journeys and
`--browser` for just the browser journeys. Without archives these narrower
runs use the locally compiled test binaries. Missing prerequisites fail the
requested run. Consult [Host acceptance](host-compose-acceptance.md) for
coverage and outstanding cases.

### Workload regression tests

The encrypted webhook subscription test uses a fresh, empty
`CITADEL_WORKLOAD_DATABASE_URL` and an isolated Core data directory. It starts
only the WebSocket listener on loopback and needs no Docker daemon.

```bash
SQLX_OFFLINE=true cargo test --locked -p citadel-server --bin citadel-server encrypted_webhooks -- --ignored
```

Use a disposable daemon and a fresh `CITADEL_WORKLOAD_DATABASE_URL` for each suite.
Set `CITADEL_RUNTIME_DOCKER_SOCKET` to the daemon's Unix socket and `DOCKER_HOST`
to the same socket with the `unix://` prefix. Preload `CITADEL_RUNTIME_IMAGE`
on that daemon. Use a Linux image with `sh`, `sleep` and `grep`.

| Suite | What it verifies |
| --- | --- |
| `deployment_runtime_local` | Port conflicts, configuration file rotation and removal, and recovery observations for the correct Apply version |
| `stack_runtime_local` with `compose_` | Partial startup, scoped environment changes, missing containers, orphan cleanup and volume contents |
| `stack_runtime_local` with `local_swarm_` | Partial rollout ownership, service pruning and environment changes on a Swarm manager |
| `swarm_service_runtime_local` | Ingress port conflicts on create and update, corrected retries and service identity |

Run the selected adapter test with `-- --ignored --test-threads=1`. Managed
Deployment files require Docker API 1.45 or newer. The Stack harness
[`test-stack-runtime.sh`](scripts/test-stack-runtime.sh) includes both Swarm
suites when `CITADEL_RUN_SWARM_LIFECYCLE=true` and the daemon is already a
Swarm manager. The zero-replica cases inspect manager state without starting tasks.

### Agent tests

For transport changes, start with the local TLS, proxy and setup tests. These
use OpenSSL and disposable fixtures and need no running Docker daemon.

```bash
SQLX_OFFLINE=true cargo test --locked -p citadel-agent --lib --test configuration --test lifecycle --test direct
SQLX_OFFLINE=true cargo test --locked -p citadel-server --lib -- config::execution::tests:: transport::tests::
SQLX_OFFLINE=true cargo test --locked -p citadel-platforms --lib node_agents::setup
```

For a proxy check, use a disposable [Nginx deployment](../docs/content/docs/operations/reverse-proxy-nginx.md)
with a private CA. Check a signed Direct request, enroll Edge through HTTPS,
then restart Edge with its identity volume and no token. Check that the private
Edge listener rejects requests without trusted HTTPS forwarding before enrollment.

#### Hybrid TLS evaluation

The Core handshake test checks the security view for both the automatic
hybrid preference and a classical-only client. Direct uses a mock Docker
endpoint. Edge exercises a Platform and a Build Pool. Supply a fresh,
disposable PostgreSQL database for each Edge run in
`CITADEL_AGENT_TEST_DATABASE_URL`. Use `sslmode=verify-full` with a trusted
fixture CA to include SQLx verification.

```bash
SQLX_OFFLINE=true cargo test --locked -p citadel-server --lib -- --exact transport::tests::tls_evidence_is_from_the_handshake_and_preserves_peer_info
SQLX_OFFLINE=true cargo test --locked -p citadel-agent --test lifecycle -- --exact direct_tls_serves_health_and_rejects_untrusted_clients
SQLX_OFFLINE=true CITADEL_TEST_HYBRID_TLS=auto cargo test --locked -p citadel-agent --test edge_intake -- --ignored --exact rust_agent_enrolls_reconnects_and_restarts_against_core_intake
```

The Edge fixture uses `auto` to exercise the production TLS defaults and needs
the OpenSSL CLI to generate certificates. Leave the test variable unset for
the packaged cleartext Edge case. For a hybrid-only check, run both Agent
commands with `CITADEL_TEST_HYBRID_TLS=1`. This test-only provider allows just
`X25519MLKEM768` so a successful handshake proves that neither peer needed
fallback. Keep the exact filters and run each in its own process.

The Direct lifecycle fixture exercises signed and connection-bound targets.
It holds a Docker event stream across renewal, revokes the enrollment and
checks that the stream terminates at both ends. It then replaces the Agent
identity on the same address and verifies that Core requires the new pin.

The isolated Direct socket test uses the OpenSSL CLI, disposable loopback
listeners and a simulated Docker daemon. It exercises a single inventory RPC
with a dedicated HTTP/2 sender. It checks concurrent startup, cross-socket
rejection, TLS termination and reconnect. Run the signed comparison with

```bash
SQLX_OFFLINE=true CITADEL_TEST_HYBRID_TLS=1 CITADEL_COMPARE_SIGNED=1 cargo test --release --locked -p citadel-agent --lib direct::session::binding_test::physical_connection_binding -- --exact --nocapture
```

The signed sample uses the current Agent client after a warmup call.
The mutual sample uses the production Core client, Agent gate and a disposable
listener. It includes connection establishment, one Core proof and one Agent
acceptance. Each sample issues 1,024 volume-name requests in batches of 16.
The fixture also exercises a fake TLS endpoint, cross-socket replay, reconnect,
pin replacement, malformed enrollment data, revocation and Core key rotation.
These timings cover a single loopback workload.

For a baseline comparison use a pre-session binary containing the previous
physical connection fixture and the current release test binary. The harness
accepts the earlier module path only for the baseline. The candidate must
contain the integrated session fixture. The old mutual series used a test-only sender
and gate. Keep that distinction when interpreting timings.

```bash
python3 test/performance/measure-direct-auth.py "$BASELINE_BINARY" "$CANDIDATE_BINARY"
```

The runner warms each executable, rotates build order across five runs
and reports median elapsed time, throughput and per-run latency percentiles.
Each binary runs its signed case first. A failed call fails the run.
By default the baseline contributes only its signed series. For two or
three builds that all use integrated sessions, include the baseline bound
series with the following command. Omit the final option for two builds.

```bash
taskset -c 2-5 python3 test/performance/measure-direct-auth.py "$BASELINE_BINARY" "$CANDIDATE_BINARY" --integrated-baseline --follow-up "$FOLLOW_UP_BINARY"
```

On Linux the instrumented fixture samples user and system ticks from
`/proc/self/stat` around each 1,024-call series. The runner reports process
CPU time per successful call, including both endpoints and the mock Docker
daemon. Use the same instrumentation on every build and keep other builds
idle while collecting results.

#### Agent cryptographic operation costs

Build the Linux release test executable and set `CANDIDATE_BINARY` to the
path Cargo prints. Run the probe alone with OpenSSL available and adjust
the CPU set to your machine.

```bash
SQLX_OFFLINE=true cargo test --locked --release -p citadel-agent --lib --no-run
CITADEL_TEST_HYBRID_TLS=1 taskset -c 2-5 "$CANDIDATE_BINARY" \
  --ignored --exact direct::performance_test::crypto::pqc_costs --nocapture
```

Each worker warms up with eight iterations before timing starts. Each
`PQC` line reports wall-clock latency percentiles in microseconds across
all samples and aggregate operations per second for one or four workers.
Key loading uses in-memory fixtures. Direct and Edge sign and verify
prebuilt messages with shared keys. For a bound proof each peer builds
the opening and acceptance transcripts, signs once and verifies once.
Each TLS sample runs both endpoints in memory with a fresh TLS 1.3 connection,
X25519MLKEM768, h2 and a verified RSA fixture certificate. Certificate
generation and TLS configuration happen before timing. These measurements
include the classical and post-quantum work together. Use the fleet tests
for networking, scheduling, persistence and reconnect costs.

#### Mixed Agent fleet

The Linux release fixture compares signed Direct, bound Direct and Edge.
It needs OpenSSL, Docker, and a disposable test host. The runner starts its
own PostgreSQL container on a random loopback port and creates a fresh
database per Edge run. It ignores any inherited Agent database URL.
Keep results outside the checkout. Adjust the CPU set to your machine.

```bash
SQLX_OFFLINE=true cargo test --locked --release -p citadel-agent --lib --no-run
# Use the executable path printed by Cargo.
taskset -c 2-5 python3 test/performance/measure-mixed-fleet.py "$CANDIDATE_BINARY" --size 100 > "$RESULTS"
```

Use `--baseline "$BASELINE_BINARY"` to interleave a second build with the
same fixture. Save each executable before rebuilding. To compare with
`4e2f2446`, apply the test module declaration and fixture to that checkout
and construct the bound acceptor with its original
`Listener(crate::app::tls_acceptor(config))`. The runner warms each series,
then rotates the order over five rounds. `--runs 1 --size 1` is a quick check.
The runner validates phase order and connection counts, including for
older fixture binaries. A failed or timed-out invocation records its build,
mode, round and reason in the JSON and makes the runner exit nonzero.
Only complete, validated phases are retained. A median requires all requested
measured rounds for that phase. Round zero is warmup.

Run the reporting regression tests without Docker or a release build with
`python3 -m unittest discover -s test/performance -v`.

Each run uses one, ten or 100 Platforms and one Build Pool. Three processes
separate Core's transport clients and intake, the Agents, and the simulated
Docker endpoints plus TCP relays. TLS is restricted to X25519MLKEM768.
Relays count encrypted TCP payload bytes in both directions without
terminating TLS. Counts include framing and control traffic and exclude
IP/TCP headers, retransmissions, database and Docker traffic. The runner
converts Linux process ticks into CPU seconds. RSS is sampled at phase
boundaries. Neither metric includes the relay or PostgreSQL process.

- Edge reports fixture registration and token creation separately from
  enrollment. Its first probes run on established sessions. Direct cold
  probes include client batch construction, dialing and authentication.
- A warm Platform serves 1,024 inventory reads at concurrency eight, below
  Edge's ordinary command limit. Each response contains 24 containers.
- Four hundred refreshes rotate across Platforms, with up to four refreshes
  in flight. Each concurrently checks health, lists containers, reads host
  metadata and consumes one daemon event before closing the stream. The
  percentiles cover a whole refresh. Twenty backup admission host checks
  and twenty Build Pool checks run alongside the refreshes.
- The relay closes every TLS socket. Direct keeps its original clients,
  Edge waits for replacement sessions. The fixture verifies a new connection
  per target and successful inventory and Build Pool reads.

This exercises the actual Agent transports. It excludes archive transfer,
build execution, browser rendering and the Core background scheduler.

#### Idle Agent fleet

Use the Linux release executable and prerequisites from the mixed fleet
fixture. Choose a new output directory outside the checkout and three
non-overlapping CPU sets. The default run takes about 90 minutes.

```bash
python3 test/performance/measure-idle-fleet.py "$CANDIDATE_BINARY" "$OUTPUT" --cpus 0,1 2,3 4,5
```

Signed Direct, bound Direct and Edge run concurrently. CPU assignments
rotate between the 1, 10 and 100 Platform stages. Each stage lasts 30
minutes, with five-second health probes and no Build Pool or inventory
traffic. Edge retains its normal heartbeat. The runner samples every ten
seconds, excludes startup from CPU and RSS statistics and saves logs,
`results.json` and `report.md`. Use `--seconds 10` only for a smoke check.
Missing descriptor samples appear as `unmeasured`. In this isolated fixture
any Signed Direct or Edge redial fails the run. Bound Direct allows one
replacement per target per full 570 seconds of actual process time.
The report keeps the observed counts even on failure.

#### Accelerated Direct renewal

The adapter regression test checks 100 renewals on a single connection
at a time. It checks that retired drivers and stream leases are released,
opening budgets recover and the Tokio task count returns to baseline.
Separate cases renew during a live event stream and between health probes.

```bash
SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --lib connectors::agent::client::session_test:: -- --nocapture
```

For a Linux fleet check, use the release executable from the mixed fleet
fixture. This mode needs OpenSSL. It uses loopback Direct listeners and
requires no database. Leave `CITADEL_TEST_IDLE_SECONDS` unset.

```bash
CITADEL_TEST_HYBRID_TLS=1 CITADEL_TEST_FLEET_MODE=renewal CITADEL_TEST_FLEET_SIZE=100 \
  "$CANDIDATE_BINARY" --ignored --exact direct::performance_test::mixed_fleet --nocapture
```

After startup the fixture advances only Core's Tokio clock by 571 seconds
per cycle. Each of 100 cycles probes every Platform and checks one Build
Pool, requires one new TLS connection per target and prints process RSS.
Repeat with `CITADEL_TEST_FLEET_MODE=inventory-renewal` to renew via
inventory reads after priming the health cache. Before the next health
probe each relay must drain to one connection within two seconds. The
fixture samples RSS at that point and checks that the probes reuse the
new connections.
The measurements capture repeated handshake pressure. They cannot estimate
idle CPU or prove that every allocation was freed.

#### Direct slow reader

Run this opt-in Linux fixture alone with OpenSSL available.

```bash
SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --lib connectors::agent::client::session_test::sustained_slow_reader -- --ignored --exact --nocapture
```

The loopback peer permits one HTTP/2 stream and pauses each upload for
250 ms. Each of 120 rounds fills the ordinary opening budget, queues health
and reconciliation calls, cancels the queued uploads and resumes the reader.
The test records charged bytes, slots, control latency and process RSS before
and after recovery. It advances Tokio time for two session renewals. Control
latency includes the deliberate pause. This synthetic pressure test excludes
Docker and uses the same process for the client and peer.

#### Direct fleet health

Run the following loop with the OpenSSL CLI available. Each process runs
121 rounds with four concurrent probes, using a distinct loopback TLS
listener, audience, client and Docker client per target. The test
checks three stream openings per target and one Docker ping per probe.
Use `--bound` with the sampler below to require mutual authentication and
check proof counts. For an accelerated Build Pool renewal check, also set
`CITADEL_TEST_POOL_FLEET=1` and `CITADEL_TEST_RENEW_FLEET=1`. This advances
Tokio time while the second health stream still has capacity.

```bash
for size in 1 10 100; do
  SQLX_OFFLINE=true CITADEL_TEST_HYBRID_TLS=1 CITADEL_TEST_FLEET_SIZE="$size" \
    cargo test --release --locked -p citadel-agent --lib direct::fleet_test::signed_health -- --ignored --exact --nocapture
done
```

The default five-second interval takes about ten minutes per size.
Set `CITADEL_TEST_ACCELERATED=1` for back-to-back rounds. This measures
stream renewal under load and cannot estimate idle CPU. All listeners
share a mock Docker endpoint and run in the test process alongside the
clients. Process memory therefore includes both sides and excludes the
Core scheduler, database and real Docker daemons.

On Linux, pass the release test executable from Cargo’s `Running unittests`
line to the sampler. It records process RSS, file descriptors and CPU
seconds per minute between seconds 30 and 590. Use `--size 100` to run a
single size. The accelerated mode reports sampled peak RSS only.

```bash
python3 test/performance/measure-direct-fleet.py "$CANDIDATE_BINARY"
python3 test/performance/measure-direct-fleet.py "$CANDIDATE_BINARY" --accelerated
python3 test/performance/measure-direct-fleet.py "$CANDIDATE_BINARY" --bound --accelerated
```

The [proxy comparisons](../docs/security/cryptographic-inventory/migration.md#r-08)
used a separate disposable harness. Record the negotiated group on each TLS
hop and use distinct daemon identities for concurrent Edge enrollments.
For `citadel-server agent-smoke`, use the same disposable Docker daemon on
both sides. This standalone command reads the optional
`CITADEL_DIRECT_ENROLLMENTS_FILE` at startup and has no database policy lookup.
Use `--build-pool` to select a `BuildAgentPool/<uuid>` entry. Bound sessions
require a direct TLS connection to the enrolled Agent. For signed requests,
check the proxy’s negotiated group for the reads and stats
stream. Expect `X25519MLKEM768` when the proxy prefers it and `X25519` when
the proxy allows only that group.

#### Agent image tests

The image tests require Bash, Docker, OpenSSL and the pinned Rust toolchain. Build the current
Core/Agent pair, then increase scope as needed:

```bash
docker build -t citadel-agent:local -f Dockerfile.agent .
docker build -t citadel-core:acceptance -f Dockerfile .
bash test/scripts/test-agent-image.sh citadel-agent:local citadel-core:acceptance
bash test/scripts/test-agent-compatibility.sh citadel-agent:local
bash test/scripts/test-agent-acceptance.sh citadel-core:acceptance citadel-agent:local
```

The compatibility/acceptance harnesses create disposable registries, databases
and privileged Docker-in-Docker daemons; they exercise real Direct/Edge and
execution behavior without passing the host socket to fixture Core. Use current
builds together, not a historical image matrix. See
[Agent development](../docs/DEVELOPMENT.md#agent-development) for connection setup.

`CITADEL_AGENT_COMPATIBILITY_CACHE_DIR` optionally retains a dedicated compilation
cache. Keep it outside the repository, separate by architecture/builder, and do
not share it across concurrent runs. Default fixture cleanup remains isolated.
Other image/runtime runners are in [scripts/](scripts/), including Stack, script
SDK and real backup acceptance. Do not substitute production daemons for fixtures.

## Updates and release tests

Fast release/setup tooling tests use private files and mocked external boundaries:

```bash
python3 -m unittest discover -s test/release -p 'test_*.py'
SQLX_OFFLINE=true cargo test --locked -p citadel-updates
SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --test instance_update_journal
SQLX_OFFLINE=true cargo test --locked -p citadel-server --test update_release_cli
```

The database regression job runs `test_development.JournalTests` against its
disposable PostgreSQL 19 container. To include it in the Python suite locally,
set `CITADEL_PREFLIGHT_PG19_CONTAINER` to a disposable container name and
`CITADEL_PREFLIGHT_PG19_USER` to a role that can create databases (default
`postgres`). The test creates and drops its own database.

Database update/preflight/bootstrap tests require the fixtures above. Checkpoint
round trips additionally need distinct empty source/target databases and compatible
PostgreSQL tools. Journal/Compose unit tests alone do not qualify actual
replacement, checkpoint restoration or a published release transition.

Build a local Core runtime image before running isolated registration acceptance:

```bash
docker build -t citadel-core:local -f Dockerfile .
python3 test/scripts/test-update-registration.py citadel-core:local --automatic
python3 test/scripts/test-update-registration.py citadel-core:local --enable-updates
```

Add `--rootless` for the real rootless fixture. These runners require Python 3 and
Docker, create their own privileged daemon and private registry, and remove only
their own resources. They check identity/key/storage preservation and registration;
they do not publish images or establish production signature trust.

### Browser and full-lifecycle PostgreSQL upgrades

With the local Core runtime image built:

```bash
python3 test/scripts/test-instance-upgrade-local.py --runtime-image citadel-core:local
python3 test/scripts/test-instance-upgrade-local.py --runtime-image citadel-core:local --database-source 19
# Optional real rootless daemon:
python3 test/scripts/test-instance-upgrade-local.py --runtime-image citadel-core:local --database-source 19 --rootless
# Retain a fixture for manual browser approval:
python3 test/scripts/test-instance-upgrade-local.py --runtime-image citadel-core:local --browser --port 18081
```

The runner builds test-only source/target executables with the pinned container
toolchain, then exercises real review, approval, replacement, interruption recovery
and checkpoint restoration. Its release discovery/trust fixture is private and
never shipped. Use `--source-tree /path/to/separate/checkout --scenario upgrade`
for a specific source revision. Run `--help` for individual interruption scenarios.
Database mode requires two distinct released PG19 minors. With 19.0 as the qualified target it exits with status 77 (not runnable). Core update scenarios can run on 19.0.

Browser mode needs installed frontend dependencies, prints its own login and leaves
approval to you. Ctrl+C cleans up its installation; private failure evidence stays
outside the checkout. Browser mode does not automatically perform the checkpoint
round trip. Real publication still requires signed artifacts and verification of
the intended source catalog against the target; see
[release publication](../docs/release-publication.md).

For the corresponding Agent replacement fixture:

```bash
python3 test/scripts/test-agent-upgrade-local.py --runtime-image citadel-core:local --agent-runtime-image citadel-agent:local
```

## Frontend and browser tests

After sequential API generation/verification, run affected tests:

```bash
npm --prefix src/frontend run test:run -- path/to/affected.test.tsx
npm run lint --prefix src/frontend
npm exec --prefix src/frontend -- tsc -b src/frontend/tsconfig.json
```

Use the full `test:run` suite for shared/broad changes; it includes architecture
checks. The [E2E guide](e2e/README.md) owns Playwright setup, smoke, runtime,
accessibility, visual, OIDC and Vault commands. Its Compose environment uses an
isolated daemon and fresh database, and some tests deliberately interrupt services
or restore data. Never direct those suites at a shared installation.

## Documentation checks

```bash
npm run validate --prefix docs
```

This validates product content and links, plus the indexes and repository
links in [specifications](../docs/specifications/README.md) and
[decisions](../docs/decisions/README.md). Check relative links in other
edited guides separately and run `git diff --check`.
Documentation-only edits do not require Rust or frontend suites.

### External secret provider smoke test

Use the isolated E2E environment and disposable accounts. Keep provider material outside the checkout. Disable capture of headers, bodies, screenshots, traces and videos for tests with real credentials. Use only disposable random application values, with a fixture image that compares the SHA-256 of the environment variable to an expected digest and reports pass/fail without printing input. Never use a real database password.

1. In Infisical create a test project, a `prod` environment and a Universal Auth machine identity with read access to `/` and `/api`. Set different `PRIMARY_DB_URL` values in both folders. In Doppler create two configs containing that key, `SECOND` and an unrelated sentinel. Issue a separate read-only Service Token per config.
2. Save each Secret Provider credential offline in **Configuration → Credentials**. Restore access, test authentication and use **Bindings → Add Binding → Secret** to map `DATABASE_URL` to `PRIMARY_DB_URL`. Test both Infisical folders and verify the matching fixture digest for each. Check the proxy prefix on self-hosted v4. For Doppler bind `SECOND` too. Verify a successful filtered read with both keys. The connector requires matching `DOPPLER_PROJECT` and `DOPPLER_CONFIG`, discards optional `DOPPLER_ENVIRONMENT` metadata and rejects unrelated keys. Replace the token with the second config’s token while keeping the first scope. Require access failure. Restore the original token.
3. Deploy a Stack using `DATABASE_URL: ${DATABASE_URL}` and the fixture image. Keep the expected digest outside the Stack spec, for example in a disposable mounted file. Rotate the remote value and update the fixture digest. Confirm no automatic restart or reminder. Redeploy the unchanged Stack and require a passing check. Repeat with saved references on a Deployment and an independent Swarm Service.
4. Revoke the identity’s access or the token. Test access and redeploy with a same-name global binding and a Compose default present. Both checks must fail. Confirm the previous workload and successful baseline are unchanged. Inspect activity, API metadata, logs, release snapshots and events using a pass/fail canary scanner. Remove disposable resources, credentials and accounts.
