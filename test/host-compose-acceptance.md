# Host Compose acceptance for #213

The current review starts from `d8988f158bdc10e28afb6c4b2cd7bc9e9733345e`. Earlier records below start from `8cf705f`. A partial control does not pass a case. Each case applies to native Local, packaged Local, Direct and Edge unless the assertion names a specific target.

## Project input preview checks

Run the [Local source fixture](scripts/test-host-stack-source.sh) for
single-input reads through both wire session formats, file bounds, aliases
and protected roles. Run `stacks_http` against disposable PostgreSQL for
authorization, graph membership and no-store responses. In
`host-source.test.tsx`, check config selection, environment reveal and hide,
private data disposal, permission loss and dirty document protection.
These checks do not establish live Direct or Edge Agent parity.

## Current database and discovery checks

Migration 0005 installs the Host schema. Migration 0006 removes the
five-minute limit on initial Link and Import reviews. Verify that an unchanged
selection remains usable past five minutes with the same valid credential.
Changed files or credentials still require review. Existing linked Stack
operations retain their time limits.

Earlier local verification on disposable PostgreSQL 19 passed all
32 migration tests, 32 Stack persistence
tests and 27 Stack HTTP tests. Loading a private project leaves discovery
unchanged. Only `CITADEL_STACK_HOST_ROOTS` supplies shared directories.

The [Local source fixture](scripts/test-host-stack-source.sh) passed private
and shared reads on both direct and activated Docker sockets with CLI 29.9.2,
Engine 29.10.2 and Compose 5.6.1. An earlier run with Compose 5.8.1 passed
private loading but could not supply a rendered model. The fixture now
reports the version mismatch before starting Docker. Verified this check
with 5.8.1. The optional rootless run stopped before
Docker startup because the runner lacks `newuidmap` and `newgidmap`.
The historical results below predate consolidation of the unpublished
migrations and do not establish current Direct or Edge Agent parity.

## Host files directory update

The [diskless guest](scripts/test-host-stack-source.sh) passed one native
and 19 packaged checks with `--probes`. Native discovery used three roots
with read-only access. The packaged executor linked projects under
`/opt/stacks`, `/home/alex/docker` and `/mnt/storage/compose`, saved changes on
a separate filesystem and refused a bind alias. Apply and rollback used
the home directory project with explicit data grants. The earlier Direct
and Edge journey results below predate this change.

## PR 254 completion review

The working changes are local. Hosted results apply only to the base.
[Documentation](https://github.com/Citadel-P/Citadel/actions/runs/52096624073)
and [dependency advisories](https://github.com/Citadel-P/Citadel/actions/runs/52096624066)
passed. [Main CI](https://github.com/Citadel-P/Citadel/actions/runs/52096624038)
was cancelled. The [aggregate Rust job](https://github.com/Citadel-P/Citadel/actions/runs/52096624038/job/161089408748)
had cancelled prerequisites. No hosted result covers these working changes.

| Review | Cases | Required evidence on the current checkout |
| --- | --- | --- |
| 1 | H09, H25, H36 | [Persistence](../src/infrastructure/adapters/tests/stack_persistence.rs) rejects changed effects on the same ID. [Live admission](scripts/host-stack-journey.sh) holds activation while a Stack-only user and an administrator read independently. The [browser](e2e/host-compose.mjs) checks the worker, logs and terminal. |
| 2 | H08, H35, H36 | [Historical checks](scripts/host-stack-review.sh) accept matching evidence and reject changed settings and a different running image after retagging. The original missing and invalid YAML cases remain. |
| 3 | H06, H19, H26, H31–H32, C8b | [Coordinated races](scripts/host-stack-review.sh) replace the project during permit delivery and during settlement. Each policy must retain its prior release after ordinary and retried settlement, with no second command. |
| 4 | H09, H22–H23 | [CLI fixtures](scripts/host-stack-cli.sh) cover full and partial replacement. A single short-bind service with an unchanged network can turn over online. Observed emptiness without named storage and disconnected turnover require review. |
| 5 | H03, H21, H30 | [Engine effects](../src/infrastructure/docker/src/client/transport/local_identity/effects.rs) cover absent, empty and explicit settings. Live Apply, native no-op and Automatic use a real image CMD and service entrypoint. |
| 6 | H07, H14, H37 | [Local capture](../src/infrastructure/adapters/tests/host_stack_local.rs) and CLI fixtures check required, defaulted, empty and ordered inputs. Rotation must change only the approved destination. Revocation must block fallback. |
| 7 | H13–H15 | [Input tests](../src/infrastructure/docker/src/stacks/host_sources/tests.rs) check service environment and label files, raw format, escapes and multiline input. Only the exact obsolete version diagnostic for a selected file is accepted. |
| 8 | H02, H09, H29 | Project actions cover single, grouped, selected and detail rows without inventing container ownership. The browser exercises occupied Add Stack and fresh import after removal. |
| Compatibility | H03, H21, C8a | [Private comparison](../src/infrastructure/docker/src/stacks/host_sources/tests.rs) checks rendered JSON, model digest and every service hash from each CLI fixture. No private model or hash is logged. Images declaring `VOLUME` remain unsupported. |

### Local checks on 27 December 2026

The source and test digest after the Agent inventory fix is
`c24add4c9ac5e9585bee41a22b8acaa9b83cf8065204080423efa5225109430e`.
Use the [digest command](#tested-working-tree) below with
`git ls-files -z --cached --others --exclude-standard --` to include the
new migration and guest script before staging. The checkout uses Rust
1.99.1 and Node 26.15.1. The disposable fixtures use PostgreSQL 19.0,
Docker CLI 29.9.2, Engine 29.10.2 and Compose 5.6.1.

| Check | Result |
| --- | --- |
| Rust libraries | 401 passed. Compose environment isolation and the private mirror check ran separately. The other 25 opt-in library tests cover separate fleet, terminal, PackageKit, Deno, host and storage fixtures and were not run. |
| Database and authorization | 32 migration tests, 31 Stack persistence tests and the container owner search test passed. The database catalog verified schema 7. |
| HTTP, structure and Agents | 27 Stack HTTP, 36 architecture and structure, 16 protocol, 31 Direct and one Edge intake and reconnect test passed. |
| Native Docker | The local reader passed on both direct and activated listeners. The rootless guest and all 14 cold executor checks passed. |
| Browser and UI | 423 frontend tests passed. TypeScript, ESLint, Prettier, OpenAPI and client generation checks passed. |
| Static checks | Clippy passed for Stacks, Platforms, Docker, Adapters, Agent and Server with warnings denied. Documentation content, links and engineering indexes passed. |

### Current guest run

The [full runner](scripts/test-host-stack-journey.sh) used source digest
`35a604cf631a52450791cf4c681e7eeba9dbcb655c64ad41e9ee7317e7f80588`
and diskless x86-64 KVM guests on Linux 7.0.0-56. The image IDs were
read from Docker inside the guests.

| Target | Image ID | HTTP and recovery | CLI round trips | Chromium groups |
| --- | --- | --- | --- | --- |
| Native Local | Native binary | Passed | 4 passed | 7 passed |
| Packaged Local | `sha256:77b53f3fbbf57a28618211f3dfb34e64909ac76cc0691017ab2bf435a58efcac` | Passed | 4 passed | 7 passed |
| Direct | `sha256:5f7f36a296c22ad80e8679cb958eb3ad7f2742c55bdda443b3cf68d0401097ef` | Passed | 4 passed | 7 passed on rerun |
| Edge | Same Agent image | Passed | 4 passed | 7 passed on rerun |

All four live journeys checked an unapproved replacement and a stable
worker under Strict and Automatic. Each rejected a live replacement before
dispatch. Each recorded Unconfirmed and kept the prior release when
inventory observed a second replacement during settlement, with and
without a transient persistence failure, under both policies. Each also
rejected a changed command and a retagged image in historical review.

The combined command exited nonzero during the Direct browser journey.
A focused run reproduced the same error on Edge. Logs for the approved
worker were available to the Stack reader, but joining its terminal was
denied. Core had stored the Agent's empty system role as a present role.
The shared inventory mapping now normalizes just the empty string and
retains the independent system flag and all named roles.

Three targeted adapter tests passed, including
`agent_inventory_distinguishes_an_absent_role_from_system_containers`.
One unrelated opt-in update inventory test was skipped. The focused
browser runs used a rebuilt native Core with the same installed Agent
image, unchanged browser assertions and a fresh guest per target. The
earlier HTTP, CLI and Local results predate that mapping fix. The
combined command has not been rerun on the later digest.

Across the combined and focused runs, 16 private mirror comparisons,
16 CLI round trips, 16 settlement races and 28 Chromium groups passed.
The [194 executor entries](#executor-journeys) map to these and the HTTP
journey groups. Multiple entries share a group. The [40 acceptance
IDs](#required-observations) also reference standalone tests and earlier
evidence. This run does not requalify every historical fixture on a new
commit. All changes remain local.

Earlier attempts stopped at the packaged comparison, a Direct approval
conflict (HTTP 409) and an editor restart. The offline test originally
tried to verify the Docker daemon from a process outside the executor.
It now compares the prepared mirror under the executor's filesystem UID
and leaves daemon checks to the live application. The comparison passed
all four packaged fixtures. Direct approval passed on a fresh guest
without changing the expected status. The earlier 409 was not reproduced.

Cleanup removed the KVM guests, temporary archives and logs, private
browser trust stores, disposable PostgreSQL container and build worker
with its cache. No deployment or hosted PR change was made.

The historical results below describe their recorded builds. They do not
automatically qualify this checkout.

## Earlier follow-up review

The local changes after the [recorded build](#tested-working-tree) address
interrupted save recovery, private file identities across selection changes
and rollback, read-only operation checks and binding drift. The named cases
and executor matrix below cover the earlier build. The four installed
executor journeys and hosted CI have not run against the follow-up changes.

The follow-up source digest is
`f31ab5ac4d9cbcf63ea7b285f2b714821d8f6c2daf1fb10900f1eb0a105d0312`
using the command below. Local verification passed 103 Stack unit tests,
29 persistence tests, 27 Stack HTTP tests, 36 architecture and structure
tests, and both system and checkpoint restore on disposable PostgreSQL 19.
The Stack frontend and frontend architecture suites passed 189 tests.
OpenAPI and generated client verification, TypeScript, ESLint, Prettier,
Rust formatting, source ownership, Clippy for Stacks, Adapters and Server,
and documentation validation passed.

### Second review

The second review covers source digest
`939a5b1645cd502db7a3b4e34a8d56d98546e394cf81a8a305c77abbb1e82589`.
The [persistence tests](../src/infrastructure/adapters/tests/stack_persistence.rs)
check the approval and monitoring graphs across a verified remap, private
dependencies introduced by a save, stale acknowledgements and suspended
access to an unverified container in a two-member batch.
The [executor tests](../src/infrastructure/docker/src/stacks/host_sources/editor/tests.rs)
exercise recovery with a missing or retired file and the private Direct and
Edge message shapes. The [editor tests](../src/frontend/src/features/stacks/form/host-source.test.tsx)
cover a delayed response after changing the selection, a rejected save,
reopening after recovery and draft retention across membership changes.

Local verification passed 543 Rust test executions. This includes 414
library and protocol tests, 31 Stack persistence tests, 27 Stack HTTP
tests, 36 architecture and structure tests, 31 Direct Agent tests and
one Edge intake and reconnect test. The last three executions covered
Compose environment isolation and the same Local source test on direct
and socket-activated Docker listeners. Both listener runs passed the C8
configuration and service hash controls with CLI 29.9.2, Compose 5.6.1
and Engine 29.10.2. Twenty-five opt-in Agent and Docker library tests
were outside this run.

The Stack UI and frontend architecture suites passed 191 tests. TypeScript,
ESLint, Prettier, Rust formatting, source ownership, Clippy for Stacks,
Docker, Agent and Adapters, and documentation validation passed.

The diskless guests passed the 14 cold executor checks and the rootless
deployment journey. The latter verified a rootless Engine, non-administrator
bind denial, live config and secret mounts, Strict admission, a no-op and
duplicate handling. The separate workstation `--rootless` source runner
could not start because `newuidmap` and `newgidmap` were missing. The guest
provided these tools privately.

The [browser suite](e2e/host-compose.mjs) passed 24 checks using locally
compiled binaries in native Local, containerized Local, Direct and Edge
guests. Each target passed all six checks, including draft retention,
access revocation, replacement log isolation, save and mobile rollback.
The installed release image results and the full CLI matrix below still
refer to the earlier build. This review did not rerun hosted CI.

## Production surfaces and test entry points

| Area | Route or module and intended suite | Cases |
| --- | --- | --- |
| Source and monitoring | host-source/review, host_sources, host_stack_local, stack_persistence | H04, H13, H14, H15 |
| Executor and authorization | host_stacks, local_identity, StackService, stacks_http, compatibility | H11, H16, H17, H29, H38 |
| Adoption and membership | import-draft, import, ownership, stack_persistence, stacks_http | H01, H02, H09, H18, H22, H23, H24, H25, H36 |
| Edit and recovery | host-source/file, host-source/saves, stacks_http | H05, H20 |
| Bindings and images | Stack Bindings, Stack Apply, stack_runtime_local | H07, H37 |
| Deployment and settlement | Apply, rollback, Releases, stack_runtime_local | H03, H06, H08, H19, H21, H26, H28, H30, H31, H32, H33, H34, H35, C8a, C8b |
| Removal and upgrades | unmanage, migrations, encryption_rotation, stacks_http | H10, H12, H27 |


## Verification record

These results cover the [identified build](#tested-working-tree) based on [8cf705f](https://github.com/Citadel-P/Citadel/commit/8cf705f85d379c1ce6f677d2d7d25baf82cda4be). Integration images are disposable builds. Nothing here certifies an untested release or a different plugin.

| Check | Result | Evidence |
| --- | --- | --- |
| [Rebuilt images](scripts/test-host-stack-journey.sh) | Passed | The final combined run after the regular backup restore fix passed 14 cold executor checks, four HTTP journeys, 16 CLI round trips and 24 browser checks across four targets. |
| Operating environment | Passed | Linux x86_64 KVM, kernel 7.0.0-56, Engine 29.10.2, Docker CLI 29.9.2, Compose 5.6.1, compose-go 2.16.1 and PostgreSQL 19.0 |
| [Browser](e2e/host-compose.mjs) | Passed | Chromium, all four targets. Six checks per target. Real Services, logs and interactive terminal, concurrent editor and retained draft, logout, pending replacement and log removal, rollback and removal at 390 px, origin enforcement, running and stopped import with both IDs preserved. |
| [Linux HTTP and CLI](scripts/host-stack-journey.sh) | Passed | Native Local and packaged Local, Core a6cd16a33116. Both ran all four CLI variants and completed the restart and offline turnover checks. Two matching scans still showed zero inherited owners. Claim recovery across two more restarts blocked replay and removal. |
| [C8a](scripts/host-stack-cli.sh) | Passed | 16 round trips. Each target tested photos_test, photos_next, root_first and root_last. All four variants retained the worker, verified a web-only update, preserved live data across rollback and detected deliberate churn. |
| [Agent HTTP and CLI](scripts/host-stack-journey.sh) | Passed | Direct and Edge each ran Agent 26399681a0c3. Both completed the CLI variants, refused the old review on reconnect and rejected access after full turnover with no observed shutdown. |
| [Missing prerequisites](scripts/test-host-stack-source.sh) | Passed | Invoking the full runner without a guest root exited nonzero with Blocked before any Docker interaction. |
| [Native recovery](scripts/host-stack-journey.sh) | Passed | After restoration neither ID received access. The fixture operator removed the affected service, revalidated storage and ran the CLI again. Citadel admitted only after a separate Strict review. |
| [Live file boundary](../src/infrastructure/docker/src/stacks/host_sources/tests.rs) | Passed | Linux inotify recorded zero opens and reads for an approved YAML document, project env file and service input after each became live storage. Positive reads on the same inodes triggered each watch. |
| [Realtime](../src/server/src/realtime/lease.rs) | Passed | 80 tests. A follow-up ran 46 filtered transport and realtime tests. Subscriber-specific Host authorization refreshed on repeated samples. |
| [Executor restart](../src/infrastructure/docker/src/client/transport/local_identity/packaged.rs) | Passed | Unit test separates the current container and process from the backing mapping. Changed image, data root, host mount, access flag and directory refused. |
| [Profiles](scripts/host-stack-cli.sh) | Passed | All four. Unknown profile refused. Explicit profile and default dotenv produced two correct containers. None with the same dotenv produced the isolated fallback and one container. The original CLI preserved IDs in both cases. |
| CLI-first review | Passed | All four. After stale vacancy denial, reviewed the existing ID on the original link. A native one-off remained outside Stack access on reimport. |
| [Automatic limits](scripts/host-stack-cli.sh) | Passed | All four. Forged, expired and replayed consent denied. Replacement, scaling, alternate literal, mixed additions, changed image under the same tag, new service, observed down/up, independent revocation and detach. |
| [Cold checks](scripts/host-stack-guest.sh) | Passed | Fourteen cold runs including missing-plugin discovery and disabled model operations. Direct socket over the host projection, dedicated mapping, UID 65532, socket group, enforced policy, mandatory Disabled and Evaluate checks, a competing system workload, a hidden nested mount and detached backing store. |
| Local source | Passed | [Files-only runner](scripts/test-host-stack-source.sh) with direct and activated listeners. The separate RootlessKit 3.4.0+dev guest also passed after checking the actual rootless Engine security option. |
| [Rootless deployment](scripts/host-stack-init.sh) | Passed | Fresh guest preparation followed by the RootlessKit journey. With only the subordinate ID mappings in the guest, checked Engine security options, denied a bind deployment to a non-admin, verified the live config and secret, confirmed the first Apply, approved the IDs and repeated the same deployment without turnover. |
| Stack runtime | Passed | 12 ignored Docker Compose cases in a separate guest, including upgraded projects. The guest had a local registry and preloaded fixture image. |
| [Registry and builds](scripts/host-stack-cli.sh) | Passed | All four fixtures. Push an image in isolation, stop the registry, refuse an unknown build run, invalidate a stale association and use a separately approved digest without changing the source. |
| [Offline turnover](scripts/host-stack-journey.sh) | Passed | Two complete checks on each target after a Core or Agent restart. Zero inherited associations despite preserved volume and approved default network exception. |
| PostgreSQL | Passed | [27 persistence tests](../src/infrastructure/adapters/tests/stack_persistence.rs), [27 HTTP tests](../src/server/tests/stacks_http.rs), 32 migration tests and one key rotation test |
| Rust libraries | Passed | 396 passed on the Linux candidate. Agent 133, Docker 160, Stacks 103, Contracts 0. 26 ignored cases. The Compose interpolation isolation case also passed in a separate invocation. |
| [Regular backup restore](../src/infrastructure/adapters/tests/citadel_system_recovery.rs) | Passed | The original ordinary bundle path retained approvals. A real PostgreSQL 19 restore now invalidates the review and deployment decision and keeps the original baseline. |
| Authentication and process execution | Passed | 38 Identity library and four credential-debug checks. 18 process-runner tests and four additional Linux tests for descendant cancellation, timeouts and command isolation. |
| [Checkpoint restore](../src/infrastructure/adapters/src/external/updates/checkpoint/recovery_tests.rs) | Passed | PostgreSQL 19 dump and restore between fresh databases. Invalid key and corrupt journal refused. Restored approval revoked, members suspended, reviews discarded, save blocked with retained journal, original database unchanged. |
| Agent mutations | Passed | Seven tests including replaced Direct connection and ambiguous mutation. |
| Architecture | Passed | 33 Server checks and three adapter checks |
| [Container UI](../src/frontend/src/features/docker-resources/containers/) | Passed | 228 tests across 27 files, including the 14 log tests in the targeted frontend run. |
| Frontend | Passed | All 2,764 frontend tests passed across 343 files. The focused run passed 196 tests across 18 files, including 176 Stack, 14 container log and six architecture tests. The earlier dependency timeout cleared on a full rerun at the original timeout. TypeScript, lint and Prettier passed. |
| Generated contracts | Passed | Generated 488 full and 337 public operations. OpenAPI check and frontend regeneration comparison passed. |
| Agent protocol | Passed | Five descriptor and 16 source and wire checks. Reviewed the added RPCs and Edge commands 135 and 136 before updating the two changed source fingerprints. |
| Direct and Edge transport | Passed | 31 Direct checks including unsigned calls to all 86 RPCs and signed plaintext denial. The Edge intake enrollment, reconnect and restart case passed against isolated PostgreSQL. |
| Interrupted settlement | Passed | Focused native, packaged, Direct and Edge guests each lost a real Apply acknowledgement after the command. Two successive Core restarts retained a single unresolved operation. Removal, payload changes and a second dispatch were blocked. |
| Stale selection | Passed | Each CLI fixture separately edited the service env file and last override with an unchanged timestamp and inode. Neither prior review issued a permit. |
| Platform inventory | Passed | 68 cases, including both parent table lock regressions. Standalone telemetry and state changes proceed with the Stack, Deployment and release tables locked. |
| Generic mutations | Passed | Each installed fixture rejected generic Apply, rollback, PATCH, malformed bodies and both orders of mixed managed and Host control and deletion. |
| Independent reservation | Passed | Two simultaneous links through Platform aliases competed for a single source tree. Only one could commit. |
| Private inputs | Passed | Each installed fixture checked stale approval after secret rotation, encrypted retention and absence of comment and value canaries in history, logs, Activities and snapshots. |
| Database catalog | Passed | Catalog regenerated and verified including 0006. Applied migrations 0001–0005 unchanged. |
| Rust lint | Passed | Workspace Clippy with all targets and warnings denied. |
| Docs | Passed | 86 pages and engineering links |
| Latest hosted CI | Blocked | [CI](https://github.com/Citadel-P/Citadel/actions/runs/51979444043), [docs](https://github.com/Citadel-P/Citadel/actions/runs/51979444039) and [advisories](https://github.com/Citadel-P/Citadel/actions/runs/51979444053) were cancelled on the base commit. No hosted commit of this working tree. |

### Tested working tree

The checkout used for the native binaries and test scripts matched the working tree on 27 December 2026. The packaged builds used the same application source and Dockerfiles. The image IDs below come from the guests at runtime.

| Input | SHA-256 |
| --- | --- |
| Source and Host test scripts | `8ad83cb6306f6f0f60ccc2b8c00ad09b5bf64472d4bd23934bb8e445939f6014` |
| Packaged Core image | `a6cd16a33116ea4812d90892c7e70672cd542c75e3ff0ab16d874c8764728cb7` |
| Direct and Edge Agent image | `26399681a0c309e3370115b94be811bc3ccb6aca352bc422ac8fadd7e6c6f028` |

This command hashes working files at tracked paths from the repository root. It excludes environment and key files. Use the same tracked paths when comparing an uncommitted checkout.

```bash
git ls-files -z -- .cargo Cargo.lock Cargo.toml Dockerfile Dockerfile.agent LICENSE .dockerignore version.json rust-toolchain.toml src 'test/scripts/*host-stack*' test/e2e/host-compose.mjs |
  LC_ALL=C sort -zu | grep -zvE '(^|/)\.env|\.(p12|pem|key|pfx)$' |
  xargs -0 sha256sum | sha256sum
```

### Failures found during verification

The first installed journeys exposed three problems. Interrupted inventory
delayed a fresh scan for 15 minutes. A review raced with member retirement.
A process restart changed the persisted mapping even when the installation
was unchanged. The rerun covered prompt reconciliation, new evidence after
retirement and stable mapping across restarts. A BusyBox test worker also
ignored the stop signal. It now handles SIGTERM, and the original stop
timeout and running and stopped import assertions passed.

The first Direct browser test used the guest CA in Chromium alone.
Playwright now uses the same temporary CA for Node requests and keeps
transport errors free of session headers. Both remote browsers passed.

The first backup test exhausted the temporary database volume after
earlier runs. The test passed in a fresh PostgreSQL instance. Isolated
Rust checks initially lacked tracked Agent examples and a release fixture.
After including those files, workspace Clippy passed with warnings denied.
The hosted checks above remain separate.

### Cleanup

All guest processes exited, discarding the disposable Engine state, CLI projects, browser profiles and guest databases. The isolated PostgreSQL container was removed. The private builder disks, image archives, test checkouts, fixture credentials and temporary logs were deleted after recording the results. No application image was published. The original checkout and its Git index were left under the developer's control.

### Commands

Use the disposable fixtures and environment variables in the [test guide](README.md). Each PostgreSQL suite uses a fresh database. Run the image commands only in an isolated builder. Save the two resulting images to the archive paths in the test guide before running the browser and full suites. The CLI and browser tests start their own guests. Tests that need access to Docker never inherit the developer context.

```bash
export SQLX_OFFLINE=true
cargo run --locked -p xtask -- database refresh-catalog
cargo run --locked -p xtask -- database verify
bash src/tools/build/generate-api.sh
cargo run --locked -p xtask -- openapi --check
npm run api:verify --prefix src/frontend
cargo fmt --all -- --check
bash test/scripts/check-source-ownership.sh
shellcheck -S error test/scripts/*host-stack*.sh
node --check test/e2e/host-compose.mjs
cargo test --locked -p citadel-stacks -p citadel-docker -p citadel-contracts -p citadel-agent --lib
cargo test --locked -p citadel-identity -p citadel-processes --lib
cargo test --locked -p citadel-identity -p citadel-processes --test process_runner --test credential_debug
cargo test --locked -p citadel-processes --test process_runner -- descendants --ignored --test-threads=1
cargo test --locked -p citadel-server --lib -- transport:: realtime::
cargo test --locked -p citadel-server --lib realtime
cargo test --locked -p citadel-contracts --test agent_protocol --test protocol_sources
cargo test --locked -p citadel-agent --test direct --test edge_intake -- --include-ignored --test-threads=1
cargo test --locked -p citadel-docker --lib compose_interpolation_excludes_core_secrets -- --ignored --test-threads=1
cargo test --locked -p citadel-adapters --test citadel_system_recovery -- --ignored --test-threads=1
cargo test --locked -p citadel-adapters --lib restores_checkpoint_and_releases_only_the_verified_fresh_database -- --ignored --test-threads=1
cargo test --locked -p citadel-adapters --test agent_mutations -- --include-ignored --test-threads=1
cargo clippy --locked --workspace --all-targets --keep-going --message-format=short -- -D warnings
cargo test --locked -p citadel-adapters --test architecture
cargo test --locked -p citadel-server --test resource_structure --test resource_architecture --test workload_architecture --test multi_resource_architecture
cargo test --locked -p citadel-database --test migrations -- --include-ignored --test-threads=1
cargo test --locked -p citadel-adapters --test platform_inventory_persistence -- --include-ignored --test-threads=1
cargo test --locked -p citadel-adapters --test encryption_rotation -- --ignored --test-threads=1
cargo test --locked -p citadel-adapters --test stack_runtime_local -- compose_ --ignored --test-threads=1
cargo test --locked -p citadel-adapters --test stack_persistence -- --ignored --test-threads=1
cargo test --locked -p citadel-server --test stacks_http -- --include-ignored --test-threads=1
bash test/scripts/test-host-stack-source.sh
bash test/scripts/test-host-stack-source.sh --rootless
bash test/scripts/prepare-host-stack-guest.sh
bash test/scripts/test-host-stack-source.sh --rootless-journey
bash test/scripts/test-host-stack-source.sh --probes
docker buildx build --network host --build-arg CARGO_BUILD_JOBS=2 --progress plain --load -t citadel-host-core:1 .
docker buildx build -f Dockerfile.agent --network host --build-arg CARGO_BUILD_JOBS=2 --progress plain --load -t citadel-host-agent:1 .
docker save citadel-host-core:1 | gzip -1 > "$CITADEL_HOST_CORE_ARCHIVE"
docker save citadel-host-agent:1 | gzip -1 > "$CITADEL_HOST_AGENT_ARCHIVE"
bash test/scripts/test-host-stack-source.sh --browser
CITADEL_HOST_GUEST_JOBS=2 bash test/scripts/test-host-stack-source.sh --full
npm --prefix src/frontend run test:run -- --maxWorkers=2
npm --prefix src/frontend run test:run -- --maxWorkers=1 src/features/stacks src/test/architecture.test.ts src/features/docker-resources/containers/container-info/container-logs.test.tsx
npm --prefix src/frontend run test:run -- src/test/architecture.test.ts
npm --prefix src/frontend run test:run -- --maxWorkers=1 src/features/docker-resources/containers
npm run lint --prefix src/frontend
npm run prettier:verify --prefix src/frontend
npm exec --prefix src/frontend -- tsc -b src/frontend/tsconfig.json
npm run validate --prefix docs
```

## Required observations

| Case | Status | Positive and rejection controls | Named test or fixture |
| --- | --- | --- | --- |
| H01 | Passed | Running and stopped import leaves IDs, start times, networks, volumes and files unchanged. No fabricated release. | `host-stack-journey.sh · reimport`, `proof` |
| H02 | Passed | Empty link, nested selection, occupied-project routing, first Apply and Strict review of the initial IDs before enabling Automatic. | `host-stack-journey.sh · first deployment`, `vacancy_race` |
| H03 | Passed | Compare native and prepared configuration and actual effects across all targets. Pass C8a. No staging paths or generated host files remain. | `round_trip · fingerprint_runtime`, `native config` |
| H04 | Passed | Constant-mtime byte edits, same-byte inode changes, invocation reorder, optional presence, removed inputs, denied roles and the multi-file requiredness regression. | `periodic_comparison_reads_only_the_approved_graph_and_compares_bytes`, `scheduled_checks_use_current_requiredness_only_for_approved_roles` |
| H05 | Passed | Preserve unedited bytes, CRLF, mode and owner. Reject stale and read-only saves. Retain the draft and support repair of an approved invalid YAML file. | `packaged_host_source_mapping`, `host-compose.mjs · editor conflict` |
| H06 | Passed | Change a dependency, member, selector, target, binding or authorization after review. Block pre-dispatch changes. Show a later disk edit as pending. | `round_trip · final override and service env`, `vacancy_race`, `host_revocation_before_and_after_a_permit_and_logout_never_confirm_stale_work` |
| H07 | Passed | Exercise binding and env precedence and provider rotation. Use canaries in YAML, comments, failures, logs, caches, audit and Agent replies. No unapproved resolution. | `private_environment`, `only_a_whole_environment_value_can_introduce_a_binding` |
| H08 | Passed | Deploy A, deploy B, roll back A. Disk stays B. Repeat with missing or invalid current YAML. Detect a missing key, missing snapshot and unsafe live dependency. | `host-stack-journey.sh · historical review`, `stack_persistence · mismatched and missing snapshots, unavailable keys` |
| H09 | Passed | CLI B then C with worker W unchanged. Strict rejects stale B approval and permits fresh C. Automatic admits eligible replacements without prompts. No transient exposure. | `host-stack-journey.sh · CLI turnover`, `host_temporary_overlap_does_not_transfer_an_approval_or_block_a_later_eligible_batch` |
| H10 | Passed | Remove management before and after deployment and offline. Zero runtime or file mutations. No reattachment or inherited consent on reimport. | `detach`, `vacancy_race`, `automatic_limits · reimport` |
| H11 | Passed | Reject spoofed labels, aliases, filesystem escapes, special objects, oversize data, wrong Agent roles and remote fallback. Prove zero forbidden reads. | `live_data_is_never_opened_as_yaml_or_as_a_previously_approved_dependency`, `discovery_never_follows_aliases_or_enumerates_data`, `local_files_only_source` |
| H12 | Passed | Test clean and populated upgrades, worker restart, interrupted save and partial startup. Regress Web Editor, Git import and rollback, Swarm conversion, ordinary Delete, mixed-source views, realtime and cleanup. | `stack_crud_releases_rollback_import_and_delete_are_transactional`, `git_only_releases_preserve_history_and_rollback_pins_the_deployed_revision`, `form.swarm.test.tsx` |
| H13 | Passed | Exercise the three-base CLI fixture, explicit project name and selection order, `.`, spaces, dollars and all environment modes. | `round_trip · photos_test`, `photos_next`, `root_first`, `root_last`, `profile_modes` |
| H14 | Passed | Test unset versus empty, alternatives, defaults, required variables, raw values, per-file expansion, comments, bare keys, multiline and dollar escaping. | `round_trip · explicit env order`, `private_environment` |
| H15 | Passed | Reject hidden consumers, incompatible tags, hooks, jobs, providers, reserved labels and CLI controls even in disabled or overridden entries. Prove zero launcher calls on static denial. | `rejects_special_files_parser_ambiguity_and_inactive_unsafe_fields` |
| H16 | Passed | Test both native listeners, packaged installation, stale pooled daemon, wrong data root, absent or remapped root, plaintext, untrusted forwarding, stale session and unauthorized discovery. | `local_files_only_source`, `packaged_host_source_mapping`, `host_read_requires_version_operation_target_and_live_session` |
| H17 | Passed | Viewer, maintainer, approver, editor, deployer and admin. Test direct endpoints, wrong action or credential, stale candidate, read revocation and no-op scan versus real evidence change. | `operator_session`, `confirmation_accepts_only_newer_unchanged_evidence` |
| H18 | Passed | Stopped members, scaled slots, one-offs, inactive profiles, orphans, duplicate candidates, inherited storage and inventory rebuild. No forced pull for `never`. | `host-stack-journey.sh · stopped worker`, `vacancy_race · one-off exclusion`, `automatic_limits`, `overlapping_slots_suspend_both_and_cannot_be_approved` |
| H19 | Passed | Pass C8b on Apply, rollback and supported lifecycle actions. Include changed live secrets, volume options, foreign endpoints and late substitutions. | `check_storage_vetoes`, `member_action`, `host_pre_dispatch_denial_and_late_storage_break_cannot_confirm_or_replay` |
| H20 | Passed | Crash at journal boundaries, late open-descriptor writes, concurrent rename, disk full, unsupported exchange and lost save acknowledgement. Preserve both recoverable versions without replay. | `journal_recovers_every_persisted_boundary_and_refuses_duplicate_writes`, `rename_between_last_check_and_exchange_keeps_competing_bytes`, `full_storage_and_failed_exchange_never_use_a_truncating_fallback` |
| H21 | Passed | Reject changed final models, unsupported binaries, oversize input, truncated evidence and uncertain success. Retry persistence only. | `surviving_reader_protects_only_its_job_and_changed_input_blocks_launch`, `host_completion_requires_nonempty_result_and_exact_job_and_challenge`, `packaged_host_source_mapping · missing plugin` |
| H22 | Passed | Full recreation, observed down/up, network continuity exception, partial reconnect and complete offline turnover. No automatic membership after loss of required continuity. | `automatic_limits · shutdown and reconnect, offline_turnover` |
| H23 | Passed | Retag to approved and unapproved identities, scale 1 → 2 → 1 and beyond bounds, allowed and unapproved env changes, mixed additions and new service. No learned limits. | `automatic_limits · scale and environment changes` |
| H24 | Passed | Expiring, replayed and forged Automatic consent, changed limits, offline revoke, grant-only suspension and live holds surviving regrant. | `automatic_limits · consent and stale revoke`, `host-stack-journey.sh · Decline`, `host_temporary_overlap_does_not_transfer_an_approval_or_block_a_later_eligible_batch` |
| H25 | Passed | Cross-Stack, alias, forged owner, privilege change and stale target. Verify outbound IDs, cached views and SQL associations before and after role loss. | `stack_persistence · verified_stack_owner`, `useStackInfoGroup` |
| H26 | Passed | Clean and takeover cases with no proxy. Keep actor, executor, outcome, membership and unknown creator distinct. | `confirmation_needs_a_complete_interval_and_only_the_reviewed_turnover` |
| H27 | Passed | Real HTTP, database, target, log and terminal paths, first membership, external changes after rollback, Agent reconnects, redacted audit and reimport. | `host-compose.mjs`, `host-stack-journey.sh` |
| H28 | Passed | Both policies with consent on and off. Revoke each independently online and offline. Off blocks even an administrator’s project mutation. | `off`, `consent`, `automatic_limits · independent revocations` |
| H29 | Passed | Remove each permission. Exercise mixed batches, public SDK, generic PATCH, duplicate links, scripts, scheduler, webhook and legacy retry. No unauthorized provider, registry or dispatch call. | `generic_requests`, `operator_session`, `stack_endpoints_enforce_auth_and_persist_apply_release_and_delete`, `webhook_cannot_dispatch_host_commands` |
| H30 | Passed | Verified no-op, A → B, unchanged W and rollback. Planned retirement succeeds. Release commit cannot grant container access. | `round_trip · replacement and rollback`, `confirmed_release_does_not_authorize_an_id` |
| H31 | Passed | Replace A before final check. Expect zero writes. Inject after final check. Record possible effects without confirmation, repair or retry. | `vacancy_race`, `host_pre_dispatch_denial_and_late_storage_break_cannot_confirm_or_replay` |
| H32 | Passed | B → C before settlement, indistinguishable histories, empty, partial or gapped evidence. Unknown creator, independent policy outcome, no false release. | `confirmation_needs_a_complete_interval_and_only_the_reviewed_turnover`, `host_link_review_and_offline_removal_do_not_authorize_apply_or_delete` |
| H33 | Passed | Revoke, regrant, cancel or lose credentials at claim, permit and commit. No stale authority or release of a newer fence. | `host_revocation_before_and_after_a_permit_and_logout_never_confirm_stale_work` |
| H34 | Passed | Lose acknowledgement, restart Core twice, reconnect Agent, concurrent aliases, duplicate and conflicting operation keys. At most one dispatch. No unlink while uncertain. | `host-stack-journey.sh · lost_ack`, `deploy · duplicate operation`, `stack_persistence · lost acknowledgement and attempt recovery` |
| H35 | Passed | Reject another source, link, Platform, Stack or healthy-only row. Keep descriptor and consent. Use historical evidence for explicit review when current YAML differs. | `host-stack-journey.sh · historical review`, `stack_persistence · snapshot substitution before permit and after dispatch, Degraded history and synthetic Healthy row` |
| H36 | Passed | Reject stale joins, name reuse and pending members across logs, health, streams, terminal, queued calls and buffers. Preserve independent Platform authority. | `host-compose.mjs · logs and terminal`, `useStackInfoGroup` |
| H37 | Passed | Change an image, registry, command, peer, mount or secret target. Verify mutable pull protection and authorized rotation. No release of private values in verification. | `private_environment`, `exact_aliases_peers_and_publish_rules_are_independent_of_the_service_hash` |
| H38 | Passed | Reject legacy, malformed, mismatched and downgraded Host commands, replayed permits, wrong sessions, oversize envelopes or truncated completion. Preserve existing non-Host contracts. | `signed_plaintext_requests_cannot_open_an_executor_or_a_host_permit`, `host_permits_follow_one_authenticated_direct_socket`, `host_mutation_is_one_use_and_bound_to_the_original_agent_session`, `host_read_requires_version_operation_target_and_live_session`, `host_completion_requires_nonempty_result_and_exact_job_and_challenge` |
| C8a | Passed | Two-service CLI round trip. Compare identity, mounts, hashes, unchanged worker, replacement and rollback. | `round_trip · native no-op`, `update`, `rollback and churn controls` |
| C8b | Passed | Reject pre-dispatch changes. Suspend and preserve data on a late change. | `c8b_storage_and_foreign_endpoint_vetoes_precede_image_access`, `check_storage_vetoes`, `c8b_metadata_is_confined_and_tracks_objects_without_reading_data`, `host_pre_dispatch_denial_and_late_storage_break_cannot_confirm_or_replay` |


## Scope of the safety checks

- The [shared Stack API view](../src/server/src/api/resources/stacks/views.rs) keeps the generic file editor, private file reveal, destructive delete and pull actions unavailable on Host links. The dedicated source editor, project review, verified control and Stop managing use independent authorization.
- The [leased worker](../src/server/src/workers/stacks.rs) checks only a reserved source graph. The [repository](../src/infrastructure/adapters/src/persistence/postgres/stacks/host.rs) fences scans separately from semantic evidence. A failed scan suspends access and cannot prove an empty project.
- [Import and reconciliation](../src/infrastructure/adapters/src/persistence/postgres/stacks/host/members.rs) own the membership projection. [Deployment settlement](../src/infrastructure/adapters/src/persistence/postgres/stacks/host/deployment.rs) checks authority again, including protected historical evidence, without adding membership.
- [Launch](../src/infrastructure/docker/src/stacks/host_sources/launch.rs) accepts reviewed full-project operations only. The [connector](../src/infrastructure/adapters/src/connectors/routing/stacks/host.rs) requires an authenticated execution receipt. A lost receipt keeps the project fenced.
- [Packaged installation](../src/infrastructure/docker/src/client/transport/local_identity/packaged.rs) checks container identity for every operation. Device, access, image, mount and directory evidence survive a process restart only on the same verified installation. The [version probe](../src/infrastructure/docker/src/stacks/host_sources/compose.rs) uses an empty private directory before the picker offers model operations.
- [Services](../src/frontend/src/features/stacks/form/hooks/useStackInfoGroup.ts) require a fresh authorized snapshot after reconnect. The [log viewer](../src/frontend/src/features/docker-resources/containers/container-info/container-logs.tsx) discards Host lines on replacement, disconnect and unmount. An independently authorized Platform retains its own access.
- [Source routing](../src/infrastructure/adapters/src/connectors/routing/stacks/host.rs) selects the local Unix socket only for Local. Direct and Edge use their own authenticated target. The read, mutation and source monitoring paths reject stale or absent targets. The executor verifies Linux Standalone and excludes build and Swarm roles.
- [Managed source guards](../src/features/stacks/src/service/mutations.rs) retain the generic PATCH, duplicate, destructive removal, drift automation, managed update and hook exclusions. The separate Host workflow keeps the original project and release evidence intact. [Source selection](../src/features/stacks/src/host/selection.rs) rejects managed settings, hooks and builds. Prebuilt image provenance uses [Host approvals](../src/infrastructure/adapters/src/persistence/postgres/stacks/host/images.rs).

## Executor journeys

Each row covers the specified target and consent state. A passing component test does not close a broader acceptance case.

| Target | Policy | Deployments | Check | Result |
| --- | --- | --- | --- | --- |
| Native Local | Strict | Off | Browser discovery and initial link | Passed |
| Native Local | Strict | Off | Browser import and Created service rows | Passed |
| Native Local | Strict | Off | Browser reimport with a stopped worker and running web container | Passed |
| Native Local | Strict | Off | CLI replacement and stale review rejection | Passed |
| Native Local | Strict | Off | Decline followed by another replacement and blocked Automatic grant | Passed |
| Native Local | Strict | Off | Empty link and denied Apply | Passed |
| Native Local | Strict | Off | Leased observation of external edit and revert | Passed |
| Native Local | Strict | Off | Mixed managed and Host routes reject all actions before mutation | Passed |
| Native Local | Strict | Off | One-off excluded from the reimported running set | Passed |
| Native Local | Strict | Off | Recovery after removing both affected web IDs | Passed |
| Native Local | Strict | Off | Reimport running and stopped IDs, no release | Passed |
| Native Local | Strict | On | Apply B with stable worker | Passed |
| Native Local | Strict | On | Approved-ID controls and live config and secret files | Passed |
| Native Local | Strict | On | Browser pending web replacement excluded from Services and logs with worker still visible | Passed |
| Native Local | Strict | On | Browser save and mobile rollback | Passed |
| Native Local | Strict | On | Browser stale save, retained draft and revoked session | Passed |
| Native Local | Strict | On | CLI-first exact review without a release | Passed |
| Native Local | Strict | On | Constant-mtime service env and final override changes | Passed |
| Native Local | Strict | On | Desktop logs and terminal | Passed |
| Native Local | Strict | On | Explicit profile and Default versus None with .env present | Passed |
| Native Local | Strict | On | First deployment and separate batch review | Passed |
| Native Local | Strict | On | Intervening CLI start invalidates first Apply | Passed |
| Native Local | Strict | On | Long forms and absolute bind round trip with replacement and rollback | Passed |
| Native Local | Strict | On | Nested first file, explicit base, raw and optional files and reversed env order | Passed |
| Native Local | Strict | On | Operator full Apply, permission vetoes and separate bind refusal | Passed |
| Native Local | Strict | On | Pinned secret rotation and changed command veto | Passed |
| Native Local | Strict | On | Published build digest and changed registry rejection | Passed |
| Native Local | Strict | On | Read-only deployment mapping | Passed |
| Native Local | Strict | On | Read-only secret storage veto and worker continuity | Passed |
| Native Local | Strict | On | Reapply B and detach | Passed |
| Native Local | Strict | On | Recovery with late write | Passed |
| Native Local | Strict | On | Reviewed save, no Docker mutation, status lookup | Passed |
| Native Local | Strict | On | Rollback A with disk B, pending replacement and stable worker | Passed |
| Native Local | Strict | On | Rollback with missing and invalid YAML | Passed |
| Native Local | Strict | On | Stale binding approval and retained canary checks | Passed |
| Native Local | Strict | On | Unacknowledged Apply remains fenced over two restarts | Passed |
| Native Local | Strict | On | Verified no-op and duplicate operation | Passed |
| Native Local | Automatic | Off | Admission after two matching CLI replacement scans and denied deployment | Passed |
| Native Local | Automatic | Off | Complete offline turnover despite approved network exception | Passed |
| Native Local | Automatic | Off | Mixed batch held without expanding limits | Passed |
| Native Local | Automatic | Off | New service holds the entire additions batch | Passed |
| Native Local | Automatic | Off | Old grant revocation cannot revoke its successor | Passed |
| Native Local | Automatic | Off | Private network replacement after observed empty project | Passed |
| Native Local | Automatic | Off | Replica ceiling and alternate literal | Passed |
| Native Local | Automatic | Off | Same tag with unapproved image held | Passed |
| Native Local | Automatic | Off | Separate administrator consent during import | Passed |
| Native Local | Automatic | On | Binding delivery, approved deployment, revocation and removal | Passed |
| Native Local | Automatic | On | Independent revocation and detach with unavailable source | Passed |
| Packaged Local | Strict | Off | Browser discovery and initial link | Passed |
| Packaged Local | Strict | Off | Browser import and Created service rows | Passed |
| Packaged Local | Strict | Off | Browser reimport with a stopped worker and running web container | Passed |
| Packaged Local | Strict | Off | CLI replacement and stale review rejection | Passed |
| Packaged Local | Strict | Off | Decline followed by another replacement and blocked Automatic grant | Passed |
| Packaged Local | Strict | Off | Empty link and denied Apply | Passed |
| Packaged Local | Strict | Off | Leased observation of external edit and revert | Passed |
| Packaged Local | Strict | Off | Mixed managed and Host routes reject all actions before mutation | Passed |
| Packaged Local | Strict | Off | One-off excluded from the reimported running set | Passed |
| Packaged Local | Strict | Off | Recovery after removing both affected web IDs | Passed |
| Packaged Local | Strict | Off | Reimport running and stopped IDs, no release | Passed |
| Packaged Local | Strict | On | Apply B with stable worker | Passed |
| Packaged Local | Strict | On | Approved-ID controls and live config and secret files | Passed |
| Packaged Local | Strict | On | Browser pending web replacement excluded from Services and logs with worker still visible | Passed |
| Packaged Local | Strict | On | Browser save and mobile rollback | Passed |
| Packaged Local | Strict | On | Browser stale save, retained draft and revoked session | Passed |
| Packaged Local | Strict | On | CLI-first exact review without a release | Passed |
| Packaged Local | Strict | On | Constant-mtime service env and final override changes | Passed |
| Packaged Local | Strict | On | Desktop logs and terminal | Passed |
| Packaged Local | Strict | On | Explicit profile and Default versus None with .env present | Passed |
| Packaged Local | Strict | On | First deployment and separate batch review | Passed |
| Packaged Local | Strict | On | Intervening CLI start invalidates first Apply | Passed |
| Packaged Local | Strict | On | Long forms and absolute bind round trip with replacement and rollback | Passed |
| Packaged Local | Strict | On | Nested first file, explicit base, raw and optional files and reversed env order | Passed |
| Packaged Local | Strict | On | Operator full Apply, permission vetoes and separate bind refusal | Passed |
| Packaged Local | Strict | On | Pinned secret rotation and changed command veto | Passed |
| Packaged Local | Strict | On | Published build digest and changed registry rejection | Passed |
| Packaged Local | Strict | On | Read-only deployment mapping | Passed |
| Packaged Local | Strict | On | Read-only secret storage veto and worker continuity | Passed |
| Packaged Local | Strict | On | Reapply B and detach | Passed |
| Packaged Local | Strict | On | Recovery with late write | Passed |
| Packaged Local | Strict | On | Reviewed save, no Docker mutation, status lookup | Passed |
| Packaged Local | Strict | On | Rollback A with disk B, pending replacement and stable worker | Passed |
| Packaged Local | Strict | On | Rollback with missing and invalid YAML | Passed |
| Packaged Local | Strict | On | Stale binding approval and retained canary checks | Passed |
| Packaged Local | Strict | On | Unacknowledged Apply remains fenced over two restarts | Passed |
| Packaged Local | Strict | On | Verified no-op and duplicate operation | Passed |
| Packaged Local | Automatic | Off | Admission after two matching CLI replacement scans and denied deployment | Passed |
| Packaged Local | Automatic | Off | Complete offline turnover despite approved network exception | Passed |
| Packaged Local | Automatic | Off | Mixed batch held without expanding limits | Passed |
| Packaged Local | Automatic | Off | New service holds the entire additions batch | Passed |
| Packaged Local | Automatic | Off | Old grant revocation cannot revoke its successor | Passed |
| Packaged Local | Automatic | Off | Private network replacement after observed empty project | Passed |
| Packaged Local | Automatic | Off | Replica ceiling and alternate literal | Passed |
| Packaged Local | Automatic | Off | Same tag with unapproved image held | Passed |
| Packaged Local | Automatic | Off | Separate administrator consent during import | Passed |
| Packaged Local | Automatic | On | Binding delivery, approved deployment, revocation and removal | Passed |
| Packaged Local | Automatic | On | Independent revocation and detach with unavailable source | Passed |
| Direct | Strict | Off | Browser discovery and initial link | Passed |
| Direct | Strict | Off | Browser import and Created service rows | Passed |
| Direct | Strict | Off | Browser reimport with a stopped worker and running web container | Passed |
| Direct | Strict | Off | CLI replacement and stale review rejection | Passed |
| Direct | Strict | Off | Decline followed by another replacement and blocked Automatic grant | Passed |
| Direct | Strict | Off | Empty link and denied Apply | Passed |
| Direct | Strict | Off | Leased observation of external edit and revert | Passed |
| Direct | Strict | Off | Mixed managed and Host routes reject all actions before mutation | Passed |
| Direct | Strict | Off | One-off excluded from the reimported running set | Passed |
| Direct | Strict | Off | Recovery after removing both affected web IDs | Passed |
| Direct | Strict | Off | Reimport running and stopped IDs, no release | Passed |
| Direct | Strict | On | Apply B with stable worker | Passed |
| Direct | Strict | On | Approved-ID controls and live config and secret files | Passed |
| Direct | Strict | On | Browser pending web replacement excluded from Services and logs with worker still visible | Passed |
| Direct | Strict | On | Browser save and mobile rollback | Passed |
| Direct | Strict | On | Browser stale save, retained draft and revoked session | Passed |
| Direct | Strict | On | CLI-first exact review without a release | Passed |
| Direct | Strict | On | Constant-mtime service env and final override changes | Passed |
| Direct | Strict | On | Desktop logs and terminal | Passed |
| Direct | Strict | On | Explicit profile and Default versus None with .env present | Passed |
| Direct | Strict | On | First deployment and separate batch review | Passed |
| Direct | Strict | On | Intervening CLI start invalidates first Apply | Passed |
| Direct | Strict | On | Long forms and absolute bind round trip with replacement and rollback | Passed |
| Direct | Strict | On | Nested first file, explicit base, raw and optional files and reversed env order | Passed |
| Direct | Strict | On | Operator full Apply, permission vetoes and separate bind refusal | Passed |
| Direct | Strict | On | Pinned secret rotation and changed command veto | Passed |
| Direct | Strict | On | Published build digest and changed registry rejection | Passed |
| Direct | Strict | On | Read-only deployment mapping | Passed |
| Direct | Strict | On | Read-only secret storage veto and worker continuity | Passed |
| Direct | Strict | On | Reapply B and detach | Passed |
| Direct | Strict | On | Recovery with late write | Passed |
| Direct | Strict | On | Reviewed save, no Docker mutation, status lookup | Passed |
| Direct | Strict | On | Rollback A with disk B, pending replacement and stable worker | Passed |
| Direct | Strict | On | Rollback with missing and invalid YAML | Passed |
| Direct | Strict | On | Stale binding approval and retained canary checks | Passed |
| Direct | Strict | On | Unacknowledged Apply remains fenced over two restarts | Passed |
| Direct | Strict | On | Verified no-op and duplicate operation | Passed |
| Direct | Automatic | Off | Admission after two matching CLI replacement scans and denied deployment | Passed |
| Direct | Automatic | Off | Agent reconnect invalidates old review | Passed |
| Direct | Automatic | Off | Complete offline turnover despite approved network exception | Passed |
| Direct | Automatic | Off | Mixed batch held without expanding limits | Passed |
| Direct | Automatic | Off | New service holds the entire additions batch | Passed |
| Direct | Automatic | Off | Old grant revocation cannot revoke its successor | Passed |
| Direct | Automatic | Off | Private network replacement after observed empty project | Passed |
| Direct | Automatic | Off | Replica ceiling and alternate literal | Passed |
| Direct | Automatic | Off | Same tag with unapproved image held | Passed |
| Direct | Automatic | Off | Separate administrator consent during import | Passed |
| Direct | Automatic | On | Binding delivery, approved deployment, revocation and removal | Passed |
| Direct | Automatic | On | Independent revocation and detach with unavailable source | Passed |
| Edge | Strict | Off | Browser discovery and initial link | Passed |
| Edge | Strict | Off | Browser import and Created service rows | Passed |
| Edge | Strict | Off | Browser reimport with a stopped worker and running web container | Passed |
| Edge | Strict | Off | CLI replacement and stale review rejection | Passed |
| Edge | Strict | Off | Decline followed by another replacement and blocked Automatic grant | Passed |
| Edge | Strict | Off | Empty link and denied Apply | Passed |
| Edge | Strict | Off | Leased observation of external edit and revert | Passed |
| Edge | Strict | Off | Mixed managed and Host routes reject all actions before mutation | Passed |
| Edge | Strict | Off | One-off excluded from the reimported running set | Passed |
| Edge | Strict | Off | Recovery after removing both affected web IDs | Passed |
| Edge | Strict | Off | Reimport running and stopped IDs, no release | Passed |
| Edge | Strict | On | Apply B with stable worker | Passed |
| Edge | Strict | On | Approved-ID controls and live config and secret files | Passed |
| Edge | Strict | On | Browser pending web replacement excluded from Services and logs with worker still visible | Passed |
| Edge | Strict | On | Browser save and mobile rollback | Passed |
| Edge | Strict | On | Browser stale save, retained draft and revoked session | Passed |
| Edge | Strict | On | CLI-first exact review without a release | Passed |
| Edge | Strict | On | Constant-mtime service env and final override changes | Passed |
| Edge | Strict | On | Desktop logs and terminal | Passed |
| Edge | Strict | On | Explicit profile and Default versus None with .env present | Passed |
| Edge | Strict | On | First deployment and separate batch review | Passed |
| Edge | Strict | On | Intervening CLI start invalidates first Apply | Passed |
| Edge | Strict | On | Long forms and absolute bind round trip with replacement and rollback | Passed |
| Edge | Strict | On | Nested first file, explicit base, raw and optional files and reversed env order | Passed |
| Edge | Strict | On | Operator full Apply, permission vetoes and separate bind refusal | Passed |
| Edge | Strict | On | Pinned secret rotation and changed command veto | Passed |
| Edge | Strict | On | Published build digest and changed registry rejection | Passed |
| Edge | Strict | On | Read-only deployment mapping | Passed |
| Edge | Strict | On | Read-only secret storage veto and worker continuity | Passed |
| Edge | Strict | On | Reapply B and detach | Passed |
| Edge | Strict | On | Recovery with late write | Passed |
| Edge | Strict | On | Reviewed save, no Docker mutation, status lookup | Passed |
| Edge | Strict | On | Rollback A with disk B, pending replacement and stable worker | Passed |
| Edge | Strict | On | Rollback with missing and invalid YAML | Passed |
| Edge | Strict | On | Stale binding approval and retained canary checks | Passed |
| Edge | Strict | On | Unacknowledged Apply remains fenced over two restarts | Passed |
| Edge | Strict | On | Verified no-op and duplicate operation | Passed |
| Edge | Automatic | Off | Admission after two matching CLI replacement scans and denied deployment | Passed |
| Edge | Automatic | Off | Agent reconnect invalidates old review | Passed |
| Edge | Automatic | Off | Complete offline turnover despite approved network exception | Passed |
| Edge | Automatic | Off | Mixed batch held without expanding limits | Passed |
| Edge | Automatic | Off | New service holds the entire additions batch | Passed |
| Edge | Automatic | Off | Old grant revocation cannot revoke its successor | Passed |
| Edge | Automatic | Off | Private network replacement after observed empty project | Passed |
| Edge | Automatic | Off | Replica ceiling and alternate literal | Passed |
| Edge | Automatic | Off | Same tag with unapproved image held | Passed |
| Edge | Automatic | Off | Separate administrator consent during import | Passed |
| Edge | Automatic | On | Binding delivery, approved deployment, revocation and removal | Passed |
| Edge | Automatic | On | Independent revocation and detach with unavailable source | Passed |
