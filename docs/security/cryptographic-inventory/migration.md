# Decisions for #210

[Summary](README.md) · [Mechanisms](inventory.md) · [Boundaries](trust-boundaries.md) · [Keys](keys-and-recovery.md)

## Current requirements

| Classification | Evidence and consequence |
|---|---|
| Recovery coverage | The original assessment found two missing Stack fields. [#223](https://github.com/Citadel-P/Citadel/issues/223) extends update acceptance and checkpoint recovery to both. See [K-03](keys-and-recovery.md#k-03) and [R-02](migration.md#r-02). Standalone `restore-system` still requires functional checks after import. |
| Agent transport | [#225](https://github.com/Citadel-P/Citadel/issues/225) validates private CA bundles and requires trusted HTTPS forwarding on the reverse-proxied Edge listener. Protect the [upstream hop](trust-boundaries.md#agent-transport-paths) separately. |
| Operator prerequisite | Default loopback HTTP, private proxy upstreams, Docker access and optional Agent TLS require a deliberately bounded network. Signed Direct openings and Edge challenges cannot keep subsequent traffic confidential. See [F-01](trust-boundaries.md#f-01) to [F-04](trust-boundaries.md#f-04). |
| Database transport | [#224](https://github.com/Citadel-P/Citadel/issues/224) enables `sslmode=verify-full` for [Core](inventory.md#c-15) and the [PG19 tools](trust-boundaries.md#database-connections). Verification is opt-in. Test trust and client identity in both environments before moving a database outside an isolated trust boundary. |
| Documentation gap | The recovery procedure lists the standard signer location. Clarify the difference between [backup collection and managed update eligibility](keys-and-recovery.md#managed-update-eligibility) for [K-04](keys-and-recovery.md#k-04), and the same-target revocation restriction in [K-08](keys-and-recovery.md#k-08). The alert guide links to older Shoutrrr 0.19.0 references while the image installer selects 0.22.1. Confirm actual channel options before promising SMTP defaults. [resources/alert-rules.md:168](../../../docs/content/docs/resources/alert-rules.md#L168) [container/install-server-deps.sh](../../../src/tools/container/install-server-deps.sh) |
| External dependency | Swarm PKI, SSH hosts, external identity, provider grants, repository keys, signing infrastructure and license issuance have separate owners. Citadel can constrain inputs and verify responses within its own boundary. See [K-07](keys-and-recovery.md#k-07) and [K-10](keys-and-recovery.md#k-10) through [K-15](keys-and-recovery.md#k-15). |
| Unanswered question | Deployment-specific certificate chains, execution host hygiene, actual negotiated transports, archive ages and retained signatures are unavailable from the checkout. Obtain redacted profile information and synthetic interoperability results. |

## Post-quantum readiness by purpose

Prioritize exposure duration and replacement lead time. A short-lived request can carry long-lived source code, a repository password or a private configuration. A license or release signature can need verification after a signer has changed. Follow the [NIST NCCoE migration guidance](https://pages.nist.gov/nccoe-migration-post-quantum-cryptography/FAQ/) for discovery and interoperability and [NIST CSWP 39 Update 1](https://csrc.nist.gov/pubs/cswp/39/upd1/considerations-for-achieving-crypto-agility/final) for maintaining operations through a change. External references in this document were consulted 2026-12-20. They describe design considerations. [C-01](inventory.md#c-01) and [C-02](inventory.md#c-02) describe the actual build.

**Provider evidence.** In the locked `rustls-0.23.46/src/crypto/` sources, `ring/mod.rs:177` lists conventional groups. The AWS-LC default list in `aws_lc_rs/mod.rs:254` includes a hybrid group (X25519MLKEM768). Its order depends on `prefer-post-quantum`, absent from the inspected normal builds. Provider availability, provider selection, a peer offer and a completed handshake are four separate facts. The [Reqwest 0.13.5 builder](https://docs.rs/reqwest/0.13.5/reqwest/struct.ClientBuilder.html) describes selectable TLS configuration. The inventory did not measure deployed connections. Key establishment says nothing about the certificate or application signature used on the same connection.

| Purpose and records | Disposition | Decision boundary and lifetime |
|---|---|---|
| TLS key establishment within Core and Agent, [C-01](inventory.md#c-01), [C-02](inventory.md#c-02), [C-04](inventory.md#c-04), [C-12](inventory.md#c-12), [C-13](inventory.md#c-13), [C-29](inventory.md#c-29) | **tested in isolation** | [R-08](#r-08) covers signed requests, Edge sessions, trust changes and proxy termination. Actual deployment result **unverified**. |
| External TLS and SSH including browser, OIDC, Git, KV, registry, SDK, alerts and object storage, [C-09](inventory.md#c-09), [C-10](inventory.md#c-10), [C-16](inventory.md#c-16), [C-19](inventory.md#c-19), [C-21](inventory.md#c-21) to [C-24](inventory.md#c-24), [C-30](inventory.md#c-30), [C-31](inventory.md#c-31) | **external dependency** | Both endpoints and each terminating proxy participate. Trust-store distribution, server certificates, SSH host and user keys and CLI packaging change separately. Long-lived payloads cross some of these hops. |
| SQLx connection and protected-hop policy, [C-15](inventory.md#c-15) | **ready for evaluation** | Verify the configured database hostname and CA before evaluating a new exchange on the direct client. DBA, PG libraries, proxies and backup tools must support the chosen profile. |
| Docker and Swarm transport, certificates and native secret distribution, [C-18](inventory.md#c-18) | **external dependency** | Daemon and cluster own node trust transitions. A local socket has no negotiated key exchange. Host access remains the decisive control. |
| Direct and Edge application authentication, [C-12](inventory.md#c-12), [C-13](inventory.md#c-13) | **requires Citadel changes** | Request proofs are short lived. Pinned public keys, Edge volumes and database bindings last across upgrades. Wire lengths, validation, audience checks, provisioning and recovery need coordinated changes. |
| OIDC tokens, TLS certificates and SSH signatures, [C-01](inventory.md#c-01), [C-09](inventory.md#c-09), [C-19](inventory.md#c-19) | **external dependency** | Coordinate supported formats, issuer metadata, certificate paths, JWK caches and trust overlap. Core's fixed ID-token accept list may also require changes. |
| Release and offline document signatures, [C-26](inventory.md#c-26), [C-27](inventory.md#c-27) | **external dependency** for publication, **requires Citadel changes** for the embedded license verifier | Signer/service and verifier must agree before new output. Preserve trusted verification of retained images and still-valid documents. Offline instances cannot rely on prompt trust refresh. |
| Stored application secrets, [C-06](inventory.md#c-06), [C-14](inventory.md#c-14), [C-17](inventory.md#c-17), [C-25](inventory.md#c-25), [C-32](inventory.md#c-32) | **requires Citadel changes** for key lifecycle | Versioned symmetric envelope is distinct from channel key establishment. Retained releases, MFA recovery verification and archives outlive deployments. Account for re-protection, rollback and old readers before key retirement. |
| Restic repository protection, [C-24](inventory.md#c-24) | **external dependency** | Match binary, repository version and access procedure. Archive decryption and S3 TLS have separate transition schedules. |
| Random generation, local passwords, OTP, HMAC, opaque tokens, browser drafts, hook proofs and comparison hashes, [C-03](inventory.md#c-03), [C-05](inventory.md#c-05) to [C-08](inventory.md#c-08), [C-11](inventory.md#c-11), [C-20](inventory.md#c-20), [C-28](inventory.md#c-28) | **not applicable** to public-key replacement | Maintain independent lifetime, secrecy, verification, format and revocation tests. A bearer, plain URL, checksum or local file does not acquire authenticated transport through a signature migration. |

## Runtime security visibility

Proposed reporting for [R-12](migration.md#r-12). The current Instance page is administrator-only. Platform readers can view Platform Security, including existing host and daemon observations. Keep Core-wide database and credential details within Instance. Restrict Platform reporting to the selected target. [instance/index.tsx:10](../../../src/frontend/src/features/instance/index.tsx#L10) [forms/platform-security.tsx:818](../../../src/frontend/src/features/platforms/forms/platform-security.tsx#L818) [platforms/security.mdx:10](../../../docs/content/docs/resources/platforms/security.mdx#L10) [platforms/security.mdx:81](../../../docs/content/docs/resources/platforms/security.mdx#L81)

Use one evidence label per claim. These describe runtime evidence, separate from the [assessment method](README.md#method).

| Label | Meaning | Example |
|---|---|---|
| **Observed** | A local process measured the property for a specific connection or operation. | Core completed a certificate check for the Direct endpoint. This requires evidence from that connection. |
| **Configured** | The effective setting or build determines a policy or capability. | The active Direct Agent policy requires HTTPS in this example. Show pending changes separately until restart. [operations/tls-and-secure-agent-transport.md:306](../../../docs/content/docs/operations/tls-and-secure-agent-transport.md#L306) |
| **Reported** | An identified peer supplied the observation. Attribute it to that peer and session. | An Edge Agent could report the TLS version it negotiated with its public endpoint. |
| **Unknown** | The evidence is missing, stale or outside Citadel’s view. | Core cannot observe how a proxy validates the Direct Agent certificate. |

Evidence and outcome answer different questions. An observed cleartext connection should read **Cleartext · Observed**. Show when and where the check ran. On disconnect or replacement, label historical data with its time and leave the current connection unknown until fresh evidence arrives.

| Proposed location | Evidence available today | What needs separate evidence |
|---|---|---|
| Instance · API and Edge ingress | [C-04](inventory.md#c-04) and [F-03](trust-boundaries.md#f-03) identify the effective listener mode and public URLs. | TLS negotiated by a public proxy and protection of each upstream. |
| Instance · PostgreSQL | [C-15](inventory.md#c-15) establishes the SQLx build capability. [F-08](trust-boundaries.md#f-08) identifies the tool settings. | Current connection, external tunnel, name verification and separate dump and restore outcomes. |
| Instance · storage and recovery | [C-14](inventory.md#c-14) identifies the field format. [C-25](inventory.md#c-25) describes snapshot and checkpoint checks. | Key rotation history, successful decryption of all retained families and an actual recovery exercise. |
| Platform · Direct Agent | [F-02](trust-boundaries.md#f-02) identifies endpoint policy and signed request authentication. | Certificate check for that endpoint, Agent listener mode and any proxy hop. |
| Platform · Edge Agent | [F-03](trust-boundaries.md#f-03) identifies the configured public URL and authenticated session. | Agent-side TLS evidence, actual termination point and proxy upstream policy. A signed reconnect does not measure transport. |

## Recommended order

These are proposed actions under [#210](https://github.com/Citadel-P/Citadel/issues/210). Scope each prerequisite to the feature that introduces the exposure. No algorithm suite, new setting or additional service is assumed.

### Before a dependent feature ships

| Action and affected profile | Owner, constraints and completion check |
|---|---|
| <a id="r-01"></a>**R-01** Extend [C-16](inventory.md#c-16) and [C-17](inventory.md#c-17) for [#167](https://github.com/Citadel-P/Citadel/issues/167). Keep provider login in Core. Bind access to the precise service, resource scope and grant. Require a verified provider connection and a protected delivery path for remote secrets. | Credentials, Bindings and connector owners. Preserve revision fences, grouped lookup, bounded cancellation and redaction. Measure requests per apply. Prove with synthetic providers that wrong scope, changed grants, redirects, refusal, timeout and missing fields stop dispatch. Check previews, activity, errors and release rows for fixture values. |
| <a id="r-02"></a>**R-02** Cover every retained envelope before adding durable protected Stack snapshots or SOPS-derived records. The [K-03](keys-and-recovery.md#k-03) Stack gap is covered by the [update acceptance](../../../src/infrastructure/adapters/tests/instance_updates/acceptance.rs) and [checkpoint recovery](../../../src/infrastructure/adapters/src/external/updates/checkpoint/recovery_tests.rs) regression tests. | Persistence and recovery owners. Include both Stack fields with optional-value semantics and bounded scans. Keep historical reads and check cost on many revisions. Verify older and current fixtures with present, missing, mismatched and malformed material. Distinguish offline key checks from completed recovery. |
| <a id="r-03"></a>**R-03** Decide which host may decrypt, edit and retain files before SOPS or [#213](https://github.com/Citadel-P/Citadel/issues/213). Define source, working copy, release and rollback semantics separately. [F-04](trust-boundaries.md#f-04) and [F-09](trust-boundaries.md#f-09). | Stacks, Agent and operator. Preserve relative paths, restrict authority to approved roots, recheck source identity before changes and bound storage. Exercise external edits, cancellation, crash cleanup, reveal, release diff, rollback and unmanage. Verify original files and running services survive detachment. No new plaintext in previews or release metadata. |

### <a id="r-08"></a>R-08 · Core and Agent TLS evaluation

**Decision for [#229](https://github.com/Citadel-P/Citadel/issues/229).** Prefer hybrid TLS 1.3 key establishment for the next Core and Agent transport trial. Keep the current defaults until operators can distinguish hybrid, classical and cleartext hops. Changing key exchange leaves certificate signatures, signed Direct requests and Edge identity proofs unchanged. [C-01](inventory.md#c-01), [K-04](keys-and-recovery.md#k-04), [K-08](keys-and-recovery.md#k-08).

**Provider selection.** At `e3b9c1c7`, an in-memory Rustls 0.23.46 comparison used fresh TLS 1.3 connections, HTTP/2 ALPN and a private CA. With the normal build features, even two explicitly selected AWS-LC peers negotiated X25519. Enabling `prefer-post-quantum` on that pair selected X25519MLKEM768. Both builds selected X25519 whenever either peer used ring. All eight configurations rejected an incorrect hostname and an untrusted issuer.

**Agent paths.** The [repeatable tests](../../../test/README.md#hybrid-tls-evaluation) restrict the test provider to X25519MLKEM768. They passed on Linux x86-64 and Linux ARM64 under QEMU. Direct checked a signed inventory read, certificate errors and unsigned RPC rejection. Edge used the real intake with a disposable PostgreSQL database for Platform and Build Pool enrollment, reconnect, restart, streaming, cancellation and revocation. These tests leave product binaries unchanged.

A separate x86-64 fixture used Core's Direct client, Edge router and listener with the Agent runtime. It compared normal startup with an AWS-LC process default installed before composition, hybrid first and classical groups still available. A loopback relay recorded the selected TLS 1.3 group from ServerHello. Each successful path carried signed Direct calls or Edge enrollment and authenticated reconnects with the retained identity.

| Connection | Client to first TLS endpoint | Proxy to destination |
|---|---|---|
| Direct or Edge, normal startup | X25519 | No proxy |
| Direct or Edge, hybrid preferred on only one side | X25519 | No proxy |
| Direct or Edge, hybrid preferred on both sides | X25519MLKEM768 | No proxy |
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

**Before rollout.** Profile client initialization and in-process reconnects on native hardware, including ARM64. Verify provider selection during full Core startup, including early database and HTTP clients. Evaluate SQLx and the PostgreSQL tools independently against [#224](https://github.com/Citadel-P/Citadel/issues/224). Decide where classical fallback is acceptable. Report each observable hop separately through [R-12](#r-12) and leave unseen hops unknown.

### Independent hardening under #210

Credential handling ([#226](https://github.com/Citadel-P/Citadel/issues/226)) and stored key rotation ([#227](https://github.com/Citadel-P/Citadel/issues/227)) can proceed independently of TLS evaluation. Use the handshake evidence from #229 for the transport section of [#228](https://github.com/Citadel-P/Citadel/issues/228).

| Action and affected profile | Owner, constraints and completion check |
|---|---|
| <a id="r-04"></a>**R-04** Reconcile exported and active key sources, particularly custom Direct signing paths, then document clean-host checks. [K-02](keys-and-recovery.md#k-02) through [K-04](keys-and-recovery.md#k-04) and [F-08](trust-boundaries.md#f-08). | Core backup and update maintainers with operators. Preserve existing bundles. Compare non-secret identity evidence, document unsupported paths and measure validation time. Use disposable fixtures for standard, external, missing and divergent keys and an old Stack revision. |
| <a id="r-05"></a>**R-05** Reconcile Edge replacement instructions with ordinary revoked-target issuance. [K-08](keys-and-recovery.md#k-08) and [F-03](trust-boundaries.md#f-03). | Platform and Agent owners. Keep revocation, stale-session fencing and node allowlists intact. Confirm supported replacement path in isolated Platform and Build Pool tests, including disconnect and retained volume. Check time offline and document the expected operator sequence. |
| <a id="r-06"></a>**R-06** Define transport guarantees per hop, starting with remote databases and remote executors. [C-04](inventory.md#c-04), [C-12](inventory.md#c-12), [C-13](inventory.md#c-13), [C-15](inventory.md#c-15). | Core, DBA and operators. Review [SQLx 0.9.0 TLS features](https://docs.rs/sqlx/0.9.0/sqlx/) and libpq independently. Preserve deliberate local profiles. Repeat the [PostgreSQL TLS test](../../../test/README.md#test-fixture-settings) for changes to SQLx, PG tools or certificate handling. Exercise both Agent directions across [each proxy path](trust-boundaries.md#agent-transport-paths), including script callbacks. Measure cold start, pool reconnect and stream overhead. |
| <a id="r-07"></a>**R-07** Review secret-bearing hooks, channel read responses, process arguments and exports in [C-20](inventory.md#c-20), [C-23](inventory.md#c-23) and [F-09](trust-boundaries.md#f-09). | Alerts, automation and UI owners. Establish who needs raw values and how to replace them. Account for existing saved URLs, API clients and retry throughput. Use sentinel fixtures to check list, read, edit, delivery, diagnostics and archive visibility by role. |
| <a id="r-12"></a>**R-12** Add [runtime security visibility](#runtime-security-visibility) for Instance administrators and authorized Platform readers. [C-04](inventory.md#c-04), [C-12](inventory.md#c-12) to [C-15](inventory.md#c-15), [C-25](inventory.md#c-25). | Core, Agent and frontend owners. Reuse existing observations first. Add peer reporting only where needed, tied to the current session. Avoid per-render probes. Test direct TLS, passthrough, termination, re-encryption and stale sessions using fixtures. Verify roles, secret redaction, bounded refresh cost and unknown status for unseen hops. |

### Stored keys and signatures

| Action and affected profile | Owner, constraints and completion check |
|---|---|
| <a id="r-09"></a>**R-09** Plan durable key identification, replacement and retirement around [K-03](keys-and-recovery.md#k-03) and [K-13](keys-and-recovery.md#k-13). | Identity, storage and backup owners. Inventory all readers first. Budget temporary space and bounded background work. Demonstrate interruptible conversion, old archive restore and MFA recovery continuity before retiring any key. Keep repository migration with its owner. |
| <a id="r-10"></a>**R-10** Coordinate signer and verifier transitions for [K-14](keys-and-recovery.md#k-14) and [K-15](keys-and-recovery.md#k-15) independently. | Release and licensing maintainers with respective issuers. Define trust distribution and sunset dates based on retained artifacts and validity. Test historical and new fixtures, unknown identities and offline behavior. Check document size limits, verification time and external tool availability. Preserve existing entitlement rules. |

### Monitor or clarify

| Action and affected profile | Owner, constraints and completion check |
|---|---|
| <a id="r-11"></a>**R-11** Track external peer support and installation provenance across [F-05](trust-boundaries.md#f-05) to [F-11](trust-boundaries.md#f-11). | Operators and release owners. Record versions and trust behavior for proxies, Docker, provider clients, restic, Shoutrrr, helper images and Cosign. Compare manual install with [Cosign verification](https://docs.sigstore.dev/cosign/verifying/verify/). Confirm actual packaging, network/offline requirements and startup cost using disposable builds before claiming parity. |

## Implications for upcoming features

No shipped provider entry, decryption integration or matching settings for these three products were found in tracked `src` or `deploy`. The provider path today is [src/secret\_providers.rs](../../../src/features/bindings/src/secret_providers.rs) and [connectors/vault.rs](../../../src/infrastructure/adapters/src/connectors/vault.rs). Current [service/adoption.rs](../../../src/features/stacks/src/service/adoption.rs) and [stacks/web-editor.md](../../../docs/content/docs/resources/stacks/web-editor.md) cover import or managed files. In-place ownership of externally edited projects is proposed separately. The decisions below concern future designs.

| Proposal | Reuse | New sensitive inputs and boundary | Required decision |
|---|---|---|---|
| Infisical | [C-16](inventory.md#c-16), [C-17](inventory.md#c-17), [F-04](trust-boundaries.md#f-04) | Service identity, project, environment, path and key scope at provider | [R-01](migration.md#r-01). Confirm authentication lifetime, scope and version semantics. Resolve on apply without persisting fetched values. |
| Doppler | [C-16](inventory.md#c-16), [C-17](inventory.md#c-17), [F-04](trust-boundaries.md#f-04) | Service credential, project/config selection and key at provider | [R-01](migration.md#r-01). Bind credential to intended config, verify requested key and define rotation on next apply. No automatic redeploy assumed. |
| SOPS | [F-04](trust-boundaries.md#f-04), [K-03](keys-and-recovery.md#k-03) where local storage is needed | Encrypted source, recipient metadata, private identity or key-service permission and transient decrypted files | [R-03](migration.md#r-03). Decide Core versus executor custody, access to prior recipients and plaintext lifetime through failure. Apply [R-02](migration.md#r-02) if introducing durable protected records. |
| Host filesystem Stacks | [F-04](trust-boundaries.md#f-04), [F-09](trust-boundaries.md#f-09), [K-11](keys-and-recovery.md#k-11) | Host files and private env, remote edit authority, execution copies and retained release snapshots | [R-03](migration.md#r-03). Define conflict and restore policy, decide whether rollback changes the source, and apply [R-02](migration.md#r-02) for protected snapshots. |
