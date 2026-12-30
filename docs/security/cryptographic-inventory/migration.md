# Decisions for #210

[Summary](README.md) · [Mechanisms](inventory.md) · [Boundaries](trust-boundaries.md) · [Keys](keys-and-recovery.md)

## Current requirements

All pre-release PQC work targets one current Citadel build across Core, Agents
and the frontend. Breaking changes are allowed. Do not add fallback readers,
compatibility migrations or mixed-version support for earlier Citadel builds.
Preserve applied database migrations and verify recovery of current-format
records, including retained revisions and backups.

| Classification | Evidence and consequence |
|---|---|
| Recovery coverage | The original assessment found two missing Stack fields. [#223](https://github.com/Citadel-P/Citadel/issues/223) extends update acceptance and checkpoint recovery to both. See [K-03](keys-and-recovery.md#k-03) and [R-02](migration.md#r-02). Standalone `restore-system` checks the field key ID before import and verifies encrypted data after commit. Functional checks remain necessary. |
| Agent transport | [#225](https://github.com/Citadel-P/Citadel/issues/225) validates private CA bundles and requires trusted HTTPS forwarding on the reverse-proxied Edge listener. Protect the [upstream hop](trust-boundaries.md#agent-transport-paths) separately. |
| Operator prerequisite | Default loopback HTTP, private proxy upstreams, Docker access and optional Agent TLS require a deliberately bounded network. Signed Direct openings and Edge challenges cannot keep subsequent traffic confidential. See [F-01](trust-boundaries.md#f-01) to [F-04](trust-boundaries.md#f-04). |
| Database transport | [#224](https://github.com/Citadel-P/Citadel/issues/224) enables `sslmode=verify-full` for [Core](inventory.md#c-15) and the [PG19 tools](trust-boundaries.md#database-connections). Verification is opt-in. Test trust and client identity in both environments before moving a database outside an isolated trust boundary. |
| Recovery and enrollment | [Custom Direct signing roots](../../content/docs/operations/control-plane-recovery.md#custom-key-sources) require a separate copy and [public key comparison](../../content/docs/operations/control-plane-recovery.md#verify-the-direct-agent-identity). A revoked ordinary Edge binding requires a [new target](../../content/docs/operations/edge-agent.md#revoke-access). See [K-04](keys-and-recovery.md#k-04) and [K-08](keys-and-recovery.md#k-08). |
| External dependency | Swarm PKI, SSH hosts, external identity, provider grants, repository keys, signing infrastructure and license issuance have separate owners. Citadel can constrain inputs and verify responses within its own boundary. See [K-07](keys-and-recovery.md#k-07) and [K-10](keys-and-recovery.md#k-10) through [K-15](keys-and-recovery.md#k-15). |
| Unanswered question | Deployment-specific certificate chains, execution host hygiene, actual negotiated transports and archive ages require operator evidence. [Release verification](#release-and-license-signing) covers two published versions. Obtain redacted profile information and synthetic interoperability results. |

## Security changes for release notes

- Core and Agent require both Ed25519 and ML-DSA-44 for Direct request
  authentication and Edge proofs. Offline licenses require both signatures.
  Release builds trust only the production licensing pair.
- Citadel TLS prefers X25519MLKEM768 where supported. Peers can still
  negotiate a classical group. A proxy negotiates each hop independently.
- SQLx prefers hybrid key exchange when PostgreSQL TLS is enabled. Backup
  and restore tools negotiate independently. Release signing remains classical.

## Post-quantum readiness by purpose

Prioritize exposure duration and replacement lead time. A short-lived request can carry long-lived source code, a repository password or a private configuration. A license or release signature can need verification after a signer has changed. Follow the [NIST NCCoE migration guidance](https://pages.nist.gov/nccoe-migration-post-quantum-cryptography/FAQ/) for discovery and interoperability and [NIST CSWP 39 Update 1](https://csrc.nist.gov/pubs/cswp/39/upd1/considerations-for-achieving-crypto-agility/final) for maintaining operations through a change. External references in this document were consulted 2026-12-20 and 2026-12-21. They describe design considerations. [C-01](inventory.md#c-01) and [C-02](inventory.md#c-02) describe the actual build.

**Provider evidence.** In the locked `rustls-0.23.46/src/crypto/` sources, `ring/mod.rs:177` lists conventional groups. The AWS-LC default list in `aws_lc_rs/mod.rs:254` includes a hybrid group (X25519MLKEM768). The [shared TLS crate](../../../src/infrastructure/tls/Cargo.toml) enables Rustls’s `prefer-post-quantum` feature, putting this group first in the AWS-LC defaults for Core and Agent builds. Provider availability, provider selection, a peer offer and a completed handshake are four separate facts. The [Reqwest 0.13.5 builder](https://docs.rs/reqwest/0.13.5/reqwest/struct.ClientBuilder.html) describes selectable TLS configuration. The inventory did not measure deployed connections. Key establishment says nothing about the certificate or application signature used on the same connection.

| Purpose and records | Disposition | Decision boundary and lifetime |
|---|---|---|
| TLS key establishment within Core and Agent, [C-01](inventory.md#c-01), [C-02](inventory.md#c-02), [C-04](inventory.md#c-04), [C-12](inventory.md#c-12), [C-13](inventory.md#c-13), [C-29](inventory.md#c-29) | **preferred by default** | [R-08](#r-08) covers signed requests, Edge sessions, trust changes and proxy termination. Actual deployment result **unverified**. |
| External TLS and SSH including browser, OIDC, Git, KV, registry, SDK, alerts and object storage, [C-09](inventory.md#c-09), [C-10](inventory.md#c-10), [C-16](inventory.md#c-16), [C-19](inventory.md#c-19), [C-21](inventory.md#c-21) to [C-24](inventory.md#c-24), [C-30](inventory.md#c-30), [C-31](inventory.md#c-31) | **external dependency** | Both endpoints and each terminating proxy participate. Trust-store distribution, server certificates, SSH host and user keys and CLI packaging change separately. Long-lived payloads cross some of these hops. |
| SQLx connection and protected-hop policy, [C-15](inventory.md#c-15) | **preferred when TLS is enabled** | Use [verified PostgreSQL TLS](../../content/docs/reference/environment-variables.mdx#verify-an-external-postgresql-server). Check server group support, poolers and libpq tools separately. |
| Docker and Swarm transport, certificates and native secret distribution, [C-18](inventory.md#c-18) | **external dependency** | Daemon and cluster own node trust transitions. A local socket has no negotiated key exchange. Host access remains the decisive control. |
| Direct and Edge application authentication, [C-12](inventory.md#c-12), [C-13](inventory.md#c-13) | **implemented** | [Protocol 3](../../agent-protocol.md#agent-signatures) requires both signatures. Replace Direct pins and enroll new Edge identities when moving from single-key deployments. |
| OIDC tokens, TLS certificates and SSH signatures, [C-01](inventory.md#c-01), [C-09](inventory.md#c-09), [C-19](inventory.md#c-19) | **external dependency** | Coordinate supported formats, issuer metadata, certificate paths, JWK caches and trust overlap. Core's fixed ID-token accept list may also require changes. |
| Release and offline document signatures, [C-26](inventory.md#c-26), [C-27](inventory.md#c-27) | **external dependency** for publication, **implemented** for hybrid offline licenses | Preserve verification of retained images. Offline instances need trusted license keys for their full validity and grace periods. See [R-10](#r-10). |
| Stored application secrets, [C-06](inventory.md#c-06), [C-14](inventory.md#c-14), [C-17](inventory.md#c-17), [C-25](inventory.md#c-25), [C-32](inventory.md#c-32) | **implemented** for offline field-key rotation | [R-09](#r-09) covers current and retained records and preserves MFA recovery verification. Earlier backups and checkpoints still require their matching keys. Rotation does not change TLS key establishment. |
| Restic repository protection, [C-24](inventory.md#c-24) | **external dependency** | Match binary, repository version and access procedure. Archive decryption and S3 TLS have separate transition schedules. |
| Random generation, local passwords, OTP, HMAC, opaque tokens, browser drafts, hook proofs and comparison hashes, [C-03](inventory.md#c-03), [C-05](inventory.md#c-05) to [C-08](inventory.md#c-08), [C-11](inventory.md#c-11), [C-20](inventory.md#c-20), [C-28](inventory.md#c-28) | **not applicable** to public-key replacement | Maintain independent lifetime, secrecy, verification, format and revocation tests. A bearer, plain URL, checksum or local file does not acquire authenticated transport through a signature migration. |

## Runtime security visibility

[#228](https://github.com/Citadel-P/Citadel/issues/228) separates administrator-only [Instance → Config → Control plane security](../../content/docs/operations/instance-settings.mdx#control-plane-security) from [Platform security](../../content/docs/resources/platforms/security.mdx#connection-security) for readers of the selected Platform. The common labels are **Configured** for running policy, **Observed** for local connection evidence, **Reported** for a peer's account and **Unknown** when evidence is unavailable.

| Location | Runtime evidence | Limits |
|---|---|---|
| Instance · API | Core's listener captures version, cipher and negotiated group once per TLS socket. The snapshot describes its own request. | Forwarded headers cannot establish a public TLS handshake. |
| Instance · PostgreSQL | Pool TLS mode and a bounded read of the current backend's `pg_stat_ssl` row, including whether a client certificate was presented. | A database proxy may use a different upstream. No claim about dump or restore tools. |
| Instance · Key sources | Source of the active field encryption and JWT keys. | No key contents, paths, rotation history or backup verification. |
| Platform · Direct Agent | Configured scheme and signing algorithms. Agent Setup reports the active bound session’s negotiated group, authentication time and process-local handshake counts. | Setup requires Write. The signed client does not report the negotiated group. No extra probe. |
| Platform · Edge Agent | The current authenticated session carries the listener's transport evidence and connection time. Closed or replaced sessions cannot supply a new snapshot. | No public proxy, node or Build Pool inference. The UI reads the session on mount, return to online and WebSocket reconnect. A replacement without a status transition may remain unseen until the next read. |

## Recommended order

These are decisions and remaining checks under [#210](https://github.com/Citadel-P/Citadel/issues/210). Scope each prerequisite to the feature that introduces the exposure. No algorithm suite, new setting or additional service is assumed.

### Before a dependent feature ships

| Action and affected profile | Owner, constraints and completion check |
|---|---|
| <a id="r-01"></a>**R-01** Verify [C-16](inventory.md#c-16) and [C-17](inventory.md#c-17) for [#167](https://github.com/Citadel-P/Citadel/issues/167). Keep provider login in Core. Bind access to the precise service, resource scope and grant. Require a verified provider connection and a protected delivery path for remote secrets. | Credentials, Bindings and connector owners. Preserve revision fences, grouped lookup, bounded cancellation and redaction. Measure requests per apply. Prove with synthetic providers that wrong scope, changed grants, redirects, refusal, timeout and missing fields stop dispatch. Check previews, activity, errors and release rows for fixture values. |
| <a id="r-02"></a>**R-02** Cover every retained envelope before adding durable protected Stack snapshots or SOPS-derived records. The [K-03](keys-and-recovery.md#k-03) Stack gap is covered by the [update acceptance](../../../src/infrastructure/adapters/tests/instance_updates/acceptance.rs) and [checkpoint recovery](../../../src/infrastructure/adapters/src/external/updates/checkpoint/recovery_tests.rs) regression tests. | Persistence and recovery owners. Include both Stack fields with optional-value semantics and bounded scans. Check the cost of reading many retained revisions. Verify current-format fixtures with present, missing, mismatched and malformed material. Distinguish offline key checks from completed recovery. |
| <a id="r-03"></a>**R-03** Decide which host may decrypt, edit and retain files before SOPS or [#213](https://github.com/Citadel-P/Citadel/issues/213). Define source, working copy, release and rollback semantics separately. [F-04](trust-boundaries.md#f-04) and [F-09](trust-boundaries.md#f-09). | Stacks, Agent and operator. Preserve relative paths, restrict authority to approved roots, recheck source identity before changes and bound storage. Exercise external edits, cancellation, crash cleanup, reveal, release diff, rollback and unmanage. Verify original files and running services survive detachment. No new plaintext in previews or release metadata. |

### <a id="r-08"></a>R-08 · Core and Agent TLS evaluation

**Decision for [#229](https://github.com/Citadel-P/Citadel/issues/229).** [Hybrid TLS key exchange](../../content/docs/operations/tls-and-secure-agent-transport.md#hybrid-tls-key-exchange) is automatic. Both services install the AWS-LC provider at startup. Core selects it before PostgreSQL admission. Classical groups remain available for interoperability. Changing key exchange leaves certificate signatures, signed Direct requests and Edge identity proofs unchanged. [C-01](inventory.md#c-01), [K-04](keys-and-recovery.md#k-04), [K-08](keys-and-recovery.md#k-08).

**Service startup check, 2026-12-21.** In an isolated Linux x86-64 trial, the Instance security API and authenticated Edge Platform view reported X25519MLKEM768 with both peers preferring hybrid. Mixed peers reported X25519. With Nginx terminating TLS and opening a verified X25519 upstream, both views reported that upstream group. With a cleartext upstream in `ReverseProxy` mode, neither view attributed the public handshake to Core. A separate verified client observed hybrid and classical negotiation on the Direct Agent listener. PostgreSQL 19 used `verify-full` and a client certificate in the hybrid and classical comparisons. The reverse proxy fixture also exercised startup with `verify-ca`. The database view confirmed TLS and certificate presentation without identifying a key exchange group.

**Provider selection.** At `e3b9c1c7`, an in-memory Rustls 0.23.46 comparison used fresh TLS 1.3 connections, HTTP/2 ALPN and a private CA. With that revision’s build features, even two explicitly selected AWS-LC peers negotiated X25519. Enabling `prefer-post-quantum` on that pair selected X25519MLKEM768. Both builds selected X25519 whenever either peer used ring. All eight configurations rejected an incorrect hostname and an untrusted issuer.

**Agent paths.** The [Direct and Edge tests](../../../test/README.md#hybrid-tls-evaluation) passed with both the automatic preference and a test provider restricted to X25519MLKEM768 on Linux x86-64 and on Linux ARM64 under QEMU. A verified client also observed X25519MLKEM768 and X25519 on the emulated ARM64 Direct listener. Direct checked a signed inventory read, certificate errors and unsigned RPC rejection. Edge used the real intake with a disposable PostgreSQL database for Platform and Build Pool enrollment, reconnect, restart, streaming, cancellation and revocation.

A separate x86-64 fixture used Core's Direct client, Edge router and listener with the Agent runtime. It compared ring with an AWS-LC process default installed before composition, hybrid first and classical groups still available. A loopback relay recorded the selected TLS 1.3 group from ServerHello. Each successful path carried signed Direct calls or Edge enrollment and authenticated reconnects with the retained identity.

| Connection | Client to first TLS endpoint | Proxy to destination |
|---|---|---|
| Direct or Edge, ring on both sides | X25519 | No proxy |
| Direct or Edge, ring on one side and AWS-LC on the other | X25519 | No proxy |
| Direct or Edge, both peers using the current hybrid preference | X25519MLKEM768 | No proxy |
| Nginx TCP passthrough with both endpoints preferring hybrid | X25519MLKEM768 | Same TLS connection |
| Nginx with hybrid enabled and verified TLS upstream | X25519MLKEM768 | X25519MLKEM768 |
| Nginx restricted to X25519 on ingress | X25519 | X25519MLKEM768 |
| Nginx to Core in ReverseProxy mode | X25519MLKEM768 | Cleartext HTTP/2 |

Nginx 1.31.11 used OpenSSL 3.5.10. Eight Edge Agents with distinct daemon identities enrolled concurrently through TCP passthrough and reconnected together after restart. Core's Direct TLS listener rejected forwarded headers. The private ReverseProxy listener required trusted HTTPS forwarding. After proxy certificate rotation, Edge rejected the new issuer with the old CA alone, then reconnected with overlapping trust and again with only the new CA. [Agent proxy boundaries](trust-boundaries.md#agent-transport-paths).

**Local cost.** The x86-64 fixture used release-profile libraries, a loopback relay and a mock Docker endpoint. Medians below cover 40 fresh Direct channels and 20 Edge process restarts per pairing. Direct time includes channel setup and the first signed inventory response. A second request reused each channel. Edge time runs from launch to session acceptance with the saved identity. CPU is main-thread time and memory is process peak RSS sampled at acceptance. These figures include startup, scheduling and application work.

| Client / server | Negotiated group | Direct | Edge restart | Edge CPU | Edge peak RSS |
|---|---|---:|---:|---:|---:|
| ring / ring | X25519 | 53 ms | 64 ms | 15 ms | 14.7 MiB |
| ring / AWS-LC | X25519 | 54 ms | 64 ms | 14 ms | 14.9 MiB |
| AWS-LC / ring | X25519 | 54 ms | 103 ms | 55 ms | 15.3 MiB |
| AWS-LC / AWS-LC | X25519MLKEM768 | 54 ms | 104 ms | 55 ms | 15.2 MiB |

The initial ClientHello and ServerHello TLS records together grew from 372 to 2,690 bytes with hybrid negotiation. The higher Edge restart cost also occurred when an AWS-LC client negotiated X25519. The comparison cannot attribute that cost to ML-KEM alone.

**PostgreSQL check, 2026-12-30.** The [mTLS fixture](../../../test/README.md#test-fixture-settings) passed against disposable PostgreSQL 19 servers restricted to TLS 1.3 and one group each, X25519MLKEM768 or X25519. The tests covered SQLx connections and PG19 dump and restore connections. The server restriction establishes interoperability for fresh connections. It does not show which group a server offering multiple groups will select.

**Remaining validation.** Profile client initialization and in-process reconnects on native hardware, including ARM64. Check external HTTPS integrations with the chosen process provider. The [PostgreSQL fixtures](README.md#open-evidence-and-review-triggers) verify CA, hostname and client certificate behavior independently of hybrid key exchange. Use [runtime security visibility](#runtime-security-visibility) to verify each observable hop separately.

### Agent authentication under [#230](https://github.com/Citadel-P/Citadel/issues/230)

Core and Agent use [dual signatures](https://csrc.nist.gov/Projects/post-quantum-cryptography/faqs)
for Direct requests, Edge enrollment and reconnects. Citadel pairs Ed25519 with
[ML-DSA-44](https://csrc.nist.gov/pubs/fips/204/final) in a fixed order.
The 2,484-byte signature fits in one 3,312-character Base64 gRPC value.
An isolated Linux x86-64 smoke test through Nginx with TLS and HTTP/2
passed signed reads, stats streaming and cancellation against a Docker API fixture.
Check total header limits on each deployed proxy. The TLS timings above
predate this signature change.

A local release-profile comparison on an Intel i7-9750H timed 2,000 pairs of
sign and verify calls after 100 warmups on the same Direct platform-info
message with keys already loaded. Median signing times were 35 µs for
Ed25519 alone and 168 µs for both signatures. Median verification was about
2.6 ms in both cases. This excludes transport, key loading and contention
from concurrent requests. ARM64 and sustained fleet load remain unmeasured.

**Concurrent authentication costs.** The [operation probe](../../../test/README.md#agent-cryptographic-operation-costs)
uses the release profile with the optimized crypto backends. We ran it ten
times on CPUs 2–5 of the i7-9750H. Each cell gives the median of the ten
per-run p50 latencies in microseconds, with their range in parentheses.
Single-worker verification varied considerably across runs, so these
measurements alone cannot establish a latency benefit from concurrency.

| Operation | One worker | Four workers |
|---|---:|---:|
| Load signing key from root | 47.8 (46.2–90.8) | 48.4 (46.0–50.3) |
| Load verification key | 4.2 (4.1–8.0) | 4.2 (4.1–4.8) |
| Sign Direct request | 107.8 (94.0–176.4) | 122.3 (114.4–135.4) |
| Verify Direct request | 82.5 (56.1–108.7) | 61.5 (57.6–67.5) |
| Sign Edge challenge | 127.2 (97.1–188.4) | 120.0 (110.1–132.0) |
| Verify Edge challenge | 105.3 (56.2–113.4) | 65.7 (61.9–67.6) |
| Bound Direct mutual proof | 394.3 (359.2–430.0) | 435.3 (417.0–456.5) |
| Full hybrid TLS handshake | 846.3 (824.2–885.2) | 966.4 (939.6–1,199.3) |

The TLS measurement includes both endpoints and RSA certificate authentication.
The proof measurement covers both signatures and verifications separately
from TLS. Neither includes network time. Edge pays the challenge cost when
opening a session. Bound Direct pays for mutual proof on each new connection.
Signed Direct signs every RPC. Core now writes that signature into a fixed
buffer and Agent decodes the five signed headers directly into their fields.
These changes preserve the signed bytes, both signature checks and replay
protection. Use the [mixed fleet](#mixed-agent-fleet-and-reconnects) to
measure the full request path.

**Direct RPC comparison.** A Linux x86-64 loopback trial compared the
classical pair at `8e418b90` with the dual-signature pair before opening queueing was introduced. Each used the release
Core client library and Agent in separate processes, a mock Docker endpoint
and the same one-container inventory response. Both processes and the relay
shared four logical CPUs on the i7-9750H. After one warmup, the relay counted
TLS bytes in both directions. CPU seconds cover the timed calls. Peak RSS
includes startup. CPU and RSS columns list the client first, then the Agent.

| Pair and workload | Calls | p95 / p99 ms | TLS bytes | CPU s | Peak RSS KiB | Failed calls |
|---|---:|---:|---:|---:|---:|---:|
| Classical, pooled | 512 | 8.8 / 11.5 | 171,634 | 0.23 / 1.97 | 10,868 / 13,160 | 0 |
| Current, pooled | 512 | 9.3 / 14.6 | 1,509,402 | 0.39 / 2.05 | 10,680 / 13,284 | 0 |
| Classical, batches of 16 | 1,024 | 116.2 / 122.2 | 310,981 | 0.20 / 3.48 | 11,364 / 14,384 | 54 |
| Current, batches of 16 | 1,024 | 117.8 / 143.9 | 2,988,556 | 0.50 / 3.48 | 11,800 / 14,400 | 107 |
| Classical, fresh channels | 100 | 66.8 / 74.8 | 269,962 | 0.81 / 0.63 | 11,688 / 12,984 | 0 |
| Current, fresh channels | 100 | 91.9 / 112.4 | 762,673 | 0.86 / 0.62 | 11,624 / 13,272 | 0 |

Latency includes failed calls. In a separate current-pair run, 75 of 1,024
calls at concurrency 16 hit the Agent's eight-opening limit. All 1,024 calls
at concurrency eight succeeded. Scheduling and competing builds varied across
runs. Pooled bytes grew about 8.8 times in both comparisons, while the
relative latency and rejection rates varied. Native ARM64 remains unmeasured.

The Agent now briefly queues excess openings. Core reuses the registered
Platform channel for Direct backup items and signs each new health stream.
Each probe on that stream still checks Docker. See [Direct authentication](../../agent-protocol.md#direct-authentication)
for the current limits. The table above measures inventory calls before these changes.

Recovery preserves the signing root. [Provisioning](../../content/docs/operations/tls-and-secure-agent-transport.md#agent-authentication)
changes for both paths. Enrollment requires a bearer or node bootstrap in addition to the signed challenge.
TLS certificates, license signatures and release signatures have separate owners.

#### Direct inventory connection experiment

The [release fixture](../../../test/README.md#hybrid-tls-evaluation) ran on Linux
x86-64 on an Intel Core i7-9750H with AWS-LC restricted to X25519MLKEM768.
Each sample issued 1,024 two-byte volume-name requests in batches of 16
against a loopback mock returning an empty list. Values are medians across
five runs after warmup. Build order alternated. All measured calls succeeded.

| Path | Calls/s | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Signed at `e6ec2309` | 330 | 45.76 | 50.39 | 84.15 |
| Signed with indexed expiry, opening buffer reuse and TCP_NODELAY | 339 | 45.19 | 50.40 | 54.85 |
| Dedicated sender and one proof, test only | 8,547 | 1.64 | 2.96 | 6.40 |

These results predate the separate Agent acceptance signature and the
per-refresh TLS trust optimization. Signed p95 was essentially unchanged.
The experimental case included a
fresh connection and one proof. Its gate rejected signature metadata on
inventory calls. It used the real volume handler and a different transport
and admission path, so the difference cannot be attributed solely to
signature cost. The signed case reused a warm channel. Both peers ran in
one process. Separate CPU, wire bytes, idle memory, mixed workloads and
production revocation were outside this measurement.

A follow-up with [independent Agent acceptance](trust-boundaries.md#f-02)
used the same fixture size, group and concurrency. The experimental sender
required one dual signature in each direction per connection. Across five
release runs after warmup, signed requests reached 347 calls/s with a
48.68 ms p95. The test-only mutual handshake reached 7,865 calls/s with a
2.67 ms p95. Both paths completed all calls. These figures compare the
complete fixture paths, including different HTTP/2 clients. They cannot
predict gains for production workloads. These measurements predate the
[opt-in production transport](../../agent-protocol.md#connection-bound-policy)
and its shared opening gate, renewal and revocation checks.

#### Connection-bound Direct transport

The integrated transport ran the same loopback inventory fixture with a
warm signed channel and a fresh bound connection. Each trial alternated
the earlier and integrated release binaries for five runs after warmup
(SHA-256 prefixes `12731650d8ed` and `f1ba0ef29108`). All requests succeeded.
The bound connection used two dual signatures across 1,024 requests,
one Core proof and one Agent acceptance. Signed mode used 1,024.

| Scheduling | Earlier signed p95 | Integrated signed p95 | Bound p95 | Integrated signed calls/s | Bound calls/s |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default | 49.89 ms | 54.16 ms | 3.78 ms | 326 | 6,776 |
| CPUs 2–5 | 53.36 ms | 50.70 ms | 2.66 ms | 341 | 7,685 |

Other builds competed for CPU. Signed p95 regressed in the first trial and
improved in the second. These trials cannot establish a consistent change
in signed performance. The bound results include connection setup and
measure the complete transport. They do not measure wire bytes or separate
Core and Agent CPU costs.

In five alternating [fleet runs](../../../test/README.md#direct-fleet-health)
per mode with 100 targets, four concurrent probes and 121 accelerated rounds,
the median cold round took **960 ms bound versus 558 ms signed**. Median
warm rounds took 14.30 ms bound and 13.12 ms signed. The median of each run's
slowest warm round was 29.63 ms bound and 347.12 ms signed. Both paths reuse
health streams. Inventory throughput gains do not predict typical probe
latency or performance on a production network.

#### Admission and revocation follow-up

The [inventory comparison](../../../test/README.md#hybrid-tls-evaluation)
ran on Linux x86-64, Intel Core i7-9750H, CPUs 2–5, with TLS restricted to
X25519MLKEM768. The three release builds used the same process CPU sampler.
The runner warmed each build and rotated their order over five rounds.
No compiler or linker activity was observed during sampling. Each series
issued 1,024 small inventory calls in batches of 16. Signed used a warm
channel and bound included a new connection. All 30,720 measured calls
succeeded. Values are medians of the five runs per build and policy.

| Build | Policy | Calls/s | p95 ms | p99 ms | Process CPU µs/success |
| --- | --- | ---: | ---: | ---: | ---: |
| `4bfdf23f` | Signed | 391 | 43.111 | 45.927 | 2,568 |
| `4bfdf23f` | Bound | 8,800 | 1.887 | 8.645 | 117 |
| `ffda29c5` | Signed | 394 | 40.994 | 42.339 | 2,539 |
| `ffda29c5` | Bound | 8,682 | 1.849 | 8.495 | 117 |
| Stream capacity and immediate file restrictions | Signed | 400 | 40.578 | 42.556 | 2,500 |
| Stream capacity and immediate file restrictions | Bound | 8,646 | 1.892 | 8.636 | 117 |

The release executables had SHA-256 prefixes `dbc12cbd480e`, `aab4b48e7718`
and `f06759b3bcfe`, respectively. CPU includes Core's client, the Agent and
the mock daemon. Linux process ticks give about 10 µs per call of resolution
in this fixture. Run ranges overlap. The results do not establish an
incremental speedup from the queue changes.

The separate [slow-reader test](../../../test/README.md#direct-slow-reader)
used the debug test build on the same CPUs. It ran 120 rounds in 31.63 s
with one available HTTP/2 stream, an 8 KiB stream window and two forced
renewals. Each stalled sample charged 33,488,960 bytes across three ordinary
and two control openings. Cancelling the queued uploads left only the
256 KiB active upload in the ordinary budget. All slots and bytes returned
after each drain. Health and data reconciliation p95 were 262.77 ms and
262.12 ms including the deliberate 250 ms pause. Combined process RSS under
load ranged from 73,644 to 74,292 KiB and ended at 74,292 KiB after drain.
RSS remained elevated after permits returned. These samples cover
short-term backpressure and recovery, with no long-term idle measurement.

#### Mixed Agent fleet and reconnects

The [mixed fleet fixture](../../../test/README.md#mixed-agent-fleet) compared
`4e2f2446` with the optimized release build on Linux x86-64, Intel Core
i7-9750H, CPUs 2–5. The release test executables had SHA-256 prefixes
`1471f88eccdd` and `971e367fef07`. The latter grew from 18.51 to 20.04 MB
including the test harness. Production image sizes were not measured.
Both used X25519MLKEM768, 100 Platforms and one Build Pool. The runner
warmed each series and rotated run order for five rounds. No compiler or
linker activity was observed during sampling.

The optimized build compiles AWS-LC and curve25519-dalek for speed, shares
the bound TLS configuration within each registration batch and avoids
issuing unused bound TLS tickets. These measurements cover the combined
changes. Each bound connection still requires a full handshake and proof.

| Transport | First probes, ms | Reconnects completed | Reconnect, ms | Mixed calls/s | Refresh p50 / p95 / p99, ms | Core / Agent CPU, s |
| --- | ---: | ---: | ---: | ---: | --- | --- |
| Signed baseline | 531 | 4/5 | — | 472 | 33.57 / 40.49 / 43.61 | 0.43 / 3.38 |
| Signed optimized | 320 | 5/5 | 252 | 3,059 | 5.13 / 7.56 / 8.48 | 0.37 / 0.49 |
| Bound baseline | 693 | 1/5 | — | 4,402 | 3.47 / 5.35 / 7.56 | 0.17 / 0.36 |
| Bound optimized | 345 | 5/5 | 304 | 4,576 | 3.32 / 5.01 / 7.31 | 0.17 / 0.33 |
| Edge baseline | 13 | 5/5 | 1,296 | 4,587 | 3.13 / 4.89 / 12.12 | 0.12 / 0.31 |
| Edge optimized | 15 | 5/5 | 1,294 | 4,518 | 3.37 / 4.97 / 10.38 | 0.12 / 0.31 |

Values are medians. Direct first probes include dialing. Edge first probes
use established sessions. Edge setup separately took 142 / 137 ms for
PostgreSQL fixture creation and token issuance, then 1,062 / 1,005 ms for
Agent startup and enrollment (baseline / optimized). Reconnects start by
cutting all sockets and end after inventory and pool checks succeed. The
five baseline failures came from local HTTP/2 dispatch cancellations that
Core classified as timeouts. The comparison exited nonzero and omitted
incomplete reconnect medians. Every earlier phase finished in all runs.

The mixed phase includes 400 refreshes with up to four in flight. Each
refresh runs four concurrent operations. With 40 host checks, CPU covers
1,640 calls in separate Core connector
and Agent processes, with 10 ms tick resolution. The simulator, TCP relays
and PostgreSQL server run separately. The following traffic figures are
medians of encrypted TCP payload bytes per successful call on the optimized
build. Inventory uses a separate 1,024-call series at concurrency eight.

| Transport | Mixed sent / received by Core, bytes | Inventory sent / received by Core, bytes | Inventory Core / Agent CPU, s | End of mixed phase Core / Agent RSS, KiB |
| --- | ---: | ---: | ---: | ---: |
| Signed | 2,147 / 920 | 2,820 / 3,544 | 0.42 / 0.48 | 32,116 / 42,700 |
| Bound | 87 / 925 | 103 / 3,568 | 0.23 / 0.34 | 23,372 / 41,624 |
| Edge | 341 / 1,151 | 310 / 3,745 | 0.15 / 0.32 | 24,172 / 55,012 |

Bound saved 2,056 bytes per mixed call (67%) and 2,694 per inventory call
(42%) against signed Direct, including both directions. Its initial
authenticated probes cost about 2,244 extra bytes per target. These
loopback results exclude archive transfers, actual builds, the UI and the
Core scheduler. RSS snapshots give no evidence about long-term idle growth.

#### Idle Agent fleet

The [idle fleet run](../../../test/README.md#idle-agent-fleet) used the
optimized build with the idle fixture (release test SHA-256 prefix
`807b37889658`) before the later cache cleanup. Signed Direct, bound Direct
and Edge ran concurrently for 30 minutes per fleet size on the same Linux
host as the mixed fleet. Each mode used a separate CPU pair, rotated
between sizes. All 119,880 timed health probes succeeded at five-second
intervals. Edge also sent its native heartbeat.

Pairs show Core connector / Agent processes. CPU is seconds per minute,
RSS is median resident memory in MiB and change compares the median of
the first and last minute of retained samples. Sampling every ten seconds
excluded the first 30 seconds. Docker simulation, relays and PostgreSQL are
outside these process measurements.

| Platforms | Mode | CPU | RSS | RSS change |
| ---: | --- | ---: | ---: | ---: |
| 1 | Signed | 0.003 / 0.003 | 13.297 / 14.180 | 0.000 / 0.008 |
| 1 | Bound | 0.004 / 0.003 | 13.844 / 14.500 | 0.020 / 0.020 |
| 1 | Edge | 0.004 / 0.004 | 14.074 / 15.656 | 0.012 / 0.021 |
| 10 | Signed | 0.008 / 0.013 | 14.691 / 16.211 | 0.160 / 0.189 |
| 10 | Bound | 0.010 / 0.015 | 14.328 / 16.461 | 0.363 / 0.322 |
| 10 | Edge | 0.014 / 0.021 | 15.152 / 18.648 | 0.100 / 0.225 |
| 100 | Signed | 0.064 / 0.126 | 27.910 / 34.758 | 1.572 / 2.207 |
| 100 | Bound | 0.076 / 0.141 | 23.844 / 35.395 | 3.617 / 2.811 |
| 100 | Edge | 0.109 / 0.186 | 23.211 / 48.098 | 1.000 / 2.145 |

Descriptor counts including the relays stayed constant in all nine runs.
Each bound target opened three replacement connections. Signed and Edge
opened none. At 100 bound targets, combined RSS rose by 6.43 MiB. The
increases across the three renewal samples were 2.54, 0.60 and 0.35 MiB.
RSS includes memory the allocator can reuse.

#### Accelerated Direct renewal

After the cache cleanup, two [accelerated runs](../../../test/README.md#accelerated-direct-renewal)
used the same release test executable (SHA-256 prefix `eafde623af24`)
on CPUs 2–5. Each run renewed 100 bound Platforms and one Build Pool
100 times with hybrid TLS. Both completed all 10,100 replacements, with
exactly one new connection per target per cycle. During the first run,
half-second samples after the first renewal showed 114–116 open file
descriptors for Core and 311–312 for the Agent process.

| Median combined Core and Agent RSS (MiB) | Cycles 1–10 | 41–50 | 71–80 | 91–100 |
| --- | ---: | ---: | ---: | ---: |
| Run 1 | 58.88 | 60.84 | 61.10 | 61.15 |
| Run 2 | 59.61 | 61.58 | 61.67 | 61.69 |

Growth slowed to 0.05 and 0.02 MiB between the last two windows.
These runs advance Core's clock and measure repeated handshakes over
18–20 seconds of wall time. They cannot rule out slower memory growth.
The cleanup releases a cached health stream when a different RPC renews
the connection. The earlier idle run only sent probes, so this fix
does not explain its RSS increase.

A separate inventory-first check (release test SHA-256 prefix
`8833d9eacb84`) primed the health cache and renewed all 100 Platforms
through inventory reads, alongside one Build Pool check per cycle. Over
100 cycles all 10,100 replacements drained to one connection per target
before the next health probes. Those 10,000 probes opened no additional
connections. This checks cleanup under accelerated renewal. It does not
repeat the 30-minute idle comparison.

#### Signed Direct fleet setup

The [fleet fixture](../../../test/README.md#direct-fleet-health) compared
loading native TLS roots per target with loading them once per registration
batch. Five alternating release runs followed a warmup on each build.
Each process used X25519MLKEM768, four concurrent probes and 121 accelerated
rounds. Setup includes the loopback listeners and Docker clients. It excludes
the first network probe. Times below are medians in milliseconds.

| Targets | Setup per-target roots | Setup batched roots | Warm round per-target roots | Warm round batched roots |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 9.13 | 10.58 | 0.20 | 0.24 |
| 10 | 87.73 | 48.43 | 1.63 | 1.39 |
| 100 | 807.19 | 459.77 | 14.64 | 14.87 |

The 100-target setup improved by 43%. The median first probe round at that
size took 649 ms on both builds. Median sampled peak RSS for the combined
process increased from 51,204 to 51,876 KiB. These runs measure setup and
stream reuse with a mock daemon. They do not measure PostgreSQL refresh time
or the cost of running separate Agent processes.

A separate ten-minute run used the five-second health cadence before
batching trust roots. One process per size ran concurrently. Each completed
121 probes per target over three signed streams per target, with no failed
probes. Linux process samples every ten seconds from seconds 30 through
590 included clients, listeners and the mock Docker server. Open descriptor
counts stayed constant at those sample points.

| Targets | Median RSS, KiB | CPU seconds per minute | Open descriptors |
| ---: | ---: | ---: | ---: |
| 1 | 14,756 | 0.008 | 15 |
| 10 | 18,228 | 0.030 | 60 |
| 100 | 51,504 | 0.266 | 510 |

### Independent hardening under #210

[#227](https://github.com/Citadel-P/Citadel/issues/227) adds [offline field-key rotation](../../content/docs/operations/control-plane-recovery.md#rotate-the-field-encryption-key). Core uses one active key and authenticates its identifier in each envelope. Rotation holds the Core lease and validates the rewritten database before commit. Earlier exports and checkpoints still require their matching keys. The command accepts current-format records only.

| Action and affected profile | Owner, constraints and completion check |
|---|---|
| <a id="r-04"></a>**R-04** Verify [backup key sources](../../content/docs/operations/control-plane-recovery.md#custom-key-sources) and [Direct identity](../../content/docs/operations/control-plane-recovery.md#verify-the-direct-agent-identity) on a clean host. [K-02](keys-and-recovery.md#k-02) through [K-04](keys-and-recovery.md#k-04), [F-08](trust-boundaries.md#f-08). | Backups check the default root against the live signer. Custom signers stay external and the manifest names the required setting. With disposable 32-byte roots, `agent-public-key` distinguished the active root from a different backup copy, reproduced the pin after restoration and rejected missing or malformed files. A complete installation drill is still outstanding. |
| <a id="r-05"></a>**R-05** Distinguish [reconnect](../../content/docs/operations/edge-agent.md#reconnects) from [replacement after revocation](../../content/docs/operations/edge-agent.md#revoke-access). [K-08](keys-and-recovery.md#k-08), [F-03](trust-boundaries.md#f-03). | Reuse the identity volume on reconnect. Revoking an enrolled identity requires a new ordinary Platform or Build Pool. Revoking only unused tokens does not. The [PostgreSQL 19 test](../../../src/infrastructure/adapters/tests/edge_transport.rs#L1081) verifies both cases and the [daemon registration check](../../../src/infrastructure/adapters/src/persistence/postgres/platforms/edge/store.rs#L1170). Measure downtime separately on the deployment. Keep Swarm node enrollment separate. |
| <a id="r-06"></a>**R-06** Define transport guarantees per hop, starting with remote databases and remote executors. [C-04](inventory.md#c-04), [C-12](inventory.md#c-12), [C-13](inventory.md#c-13), [C-15](inventory.md#c-15). | Core, DBA and operators. Review [SQLx 0.9.1 TLS features](https://docs.rs/sqlx/0.9.1/sqlx/) and libpq independently. Preserve deliberate local profiles. Repeat the [PostgreSQL TLS test](../../../test/README.md#test-fixture-settings) for changes to SQLx, PG tools or certificate handling. Exercise both Agent directions across [each proxy path](trust-boundaries.md#agent-transport-paths), including script callbacks. Measure cold start, pool reconnect and stream overhead. |
| <a id="r-07"></a>**R-07** Protect webhook secrets and notification channels in [C-20](inventory.md#c-20) and [C-23](inventory.md#c-23). | #226 encrypts stored fields under [K-03](keys-and-recovery.md#k-03), including retained workload snapshots. Plaintext values are unsupported. Channel responses omit the URL. PATCH preserves an omitted URL for the same destination. Delivery uses the child environment and stdin. Restrict host process access and protect earlier database exports and [F-09](trust-boundaries.md#f-09) backups. |
| <a id="r-12"></a>**R-12** Maintain [runtime security visibility](#runtime-security-visibility) for Instance administrators and authorized Platform readers. [C-04](inventory.md#c-04), [C-12](inventory.md#c-12) to [C-15](inventory.md#c-15), [C-25](inventory.md#c-25). | Core, Agent and frontend owners. Reuse existing observations first. Add peer reporting only where needed, tied to the current session. Avoid per-render probes. Test direct TLS, passthrough, termination, re-encryption and stale sessions using fixtures. Verify roles, secret redaction, bounded refresh cost and unknown status for unseen hops. |

### Stored keys and signatures

| Action and affected profile | Owner, constraints and completion check |
|---|---|
| <a id="r-09"></a>**R-09** Rotate [K-03](keys-and-recovery.md#k-03) offline. [K-13](keys-and-recovery.md#k-13) stays under repository-owner control. | Core verifies the new key against the full database in one transaction. Allow downtime and WAL space. Rehearse restoring each retained backup with the matching key. Tests cover a late failure, retry after commit and continued MFA recovery-code verification. |
| <a id="r-10"></a>**R-10** Prepare [release and license signing](#release-and-license-signing) independently under [#231](https://github.com/Citadel-P/Citadel/issues/231). | Release maintainers verify retained and new images against [K-14](keys-and-recovery.md#k-14). Licensing maintainers coordinate the issuer, portal and Core under [K-15](keys-and-recovery.md#k-15). |

### Release and license signing

**Offline licenses.** Core accepts only schema 2 with explicit capabilities.
The private issuer and Core use the Citadel-specific protected algorithm
`Citadel-Ed25519-ML-DSA-44-v1` with `typ=citadel-license+jws`. No installed
licenses required conversion. There is no single-signature fallback.

- The protected `kid` selects a pinned public pair. Release Core trusts the production
  pair only. Debug builds also accept the development pair. Fixture keys are excluded from
  Core's default trust. The public file is unpadded Base64url over the
  32-byte Ed25519 key followed by the 1,312-byte ML-DSA-44 key.
- Both keys sign the exact ASCII `encodedHeader.encodedPayload`. The third
  Base64url segment contains the 64-byte Ed25519 signature followed by the
  2,420-byte ML-DSA-44 signature. Core requires [both signatures](https://csrc.nist.gov/projects/post-quantum-cryptography/faqs)
  before processing claims. Tests cover missing and mixed signatures, modified
  content, unsupported algorithms, unknown IDs and incorrect lengths. A
  [disposable issuer fixture](../../../src/infrastructure/adapters/tests/license_issuer.rs)
  checks the real issuer format and rejection by the default trust set.
- The verifier shares the fixed signature encoding with [Agent authentication](../../../src/infrastructure/agent-auth/src/signatures.rs).
  License issuance uses separate roots and derivation labels. A change to either
  format must keep the other protocol's fixtures passing.
- For rotation, distribute each new public pair to Core and the portal before
  issuance. Retain the prior pair through its last valid grace period. Back up
  the encrypted issuer root separately from its password, archive and registry.

An isolated Rust fixture with disposable keys produced a 3,904-byte Team
document including a 3,312-character signature segment. Core limits documents
to 65,536 bytes. The fixture rejected each signature alone, mutations to either
signature and a changed message. Median verification took about 2.2 ms across
1,000 optimized runs after 100 warmups on an Intel i7-9750H with loaded keys.
This measurement excludes parsing, issuer execution and storage.

**Release images.** Keep keyless [Cosign verification](https://docs.sigstore.dev/cosign/verifying/verify/)
with the current public Sigstore service. Release signing remains classical.
[Sigstore’s roadmap](https://blog.sigstore.dev/pqc-sigstore/) targets a separate
production PQC service and trust root for mid-2027. Revisit this decision when
both clients support that service. Follow the [release checks](../../release-publication.md#image-signature-checks)
before changing signing policy.

On 2026-12-21, the [CI installer](../../../.github/workflows/ci.yml) default
(Cosign 2.5.2) and the [distribution package](../../../src/tools/container/install-server-deps.sh)
in a local Core build (3.0.6) verified the Core and Agent digests on GHCR and
Docker Hub for [v0.2.0](https://github.com/Citadel-P/Citadel/releases/tag/v0.2.0)
and [v0.1.11](https://github.com/Citadel-P/Citadel/releases/tag/v0.1.11).
All 16 checks passed. Both clients rejected the wrong workflow tag, wrong
issuer and an unsigned digest for v0.2.0 Core on GHCR. Candidate tests used
fixtures. A newly signed candidate still needs verification in the release workflow.

### Monitor or clarify

| Action and affected profile | Owner, constraints and completion check |
|---|---|
| <a id="r-11"></a>**R-11** Track external peer support and installation provenance across [F-05](trust-boundaries.md#f-05) to [F-11](trust-boundaries.md#f-11). | Operators and release owners. Record versions and trust behavior for proxies, Docker, provider clients, restic, Shoutrrr, helper images and Cosign. Compare manual install with [Cosign verification](https://docs.sigstore.dev/cosign/verifying/verify/). Confirm actual packaging, network/offline requirements and startup cost using disposable builds before claiming parity. |

## Provider verification and upcoming features

Infisical and Doppler use the [shared resolver](../../../src/infrastructure/adapters/src/persistence/postgres/bindings/providers.rs). Check [live interoperability](../../../test/README.md#external-secret-provider-smoke-test) separately from fixture results. SOPS remains outside this integration.

| Proposal | Reuse | New sensitive inputs and boundary | Required decision |
|---|---|---|---|
| Infisical | [C-16](inventory.md#c-16), [C-17](inventory.md#c-17), [F-04](trust-boundaries.md#f-04) | Service identity, project, environment, path and key scope at provider | [R-01](migration.md#r-01). Confirm authentication lifetime, scope and version semantics. Resolve on apply without persisting fetched values. |
| Doppler | [C-16](inventory.md#c-16), [C-17](inventory.md#c-17), [F-04](trust-boundaries.md#f-04) | Service credential, project/config selection and key at provider | [R-01](migration.md#r-01). Bind credential to intended config, verify requested key and define rotation on next apply. No automatic redeploy assumed. |
| SOPS | [F-04](trust-boundaries.md#f-04), [K-03](keys-and-recovery.md#k-03) where local storage is needed | Encrypted source, recipient metadata, private identity or key-service permission and transient decrypted files | [R-03](migration.md#r-03). Decide Core versus executor custody, access to prior recipients and plaintext lifetime through failure. Apply [R-02](migration.md#r-02) if introducing durable protected records. |
| Host filesystem Stacks | [F-04](trust-boundaries.md#f-04), [F-09](trust-boundaries.md#f-09), [K-11](keys-and-recovery.md#k-11) | Host files and private env, remote edit authority, execution copies and retained release snapshots | [R-03](migration.md#r-03). Define conflict and restore policy, decide whether rollback changes the source, and apply [R-02](migration.md#r-02) for protected snapshots. |
