# Citadel cryptographic inventory and trust boundaries

## Decision summary

1. **The default installation trusts the local host and deployment network.** Installed Compose publishes loopback HTTP. Core verifies identities and permissions, protects selected fields and authenticates Agent requests or sessions. TLS termination, private upstreams, Docker access, database isolation and disk protection require operator decisions. The [#224 follow-up](migration.md#r-06) enables verified PostgreSQL TLS through an explicit database URL. HTTPS can terminate at a proxy. [Check each hop separately](trust-boundaries.md#agent-transport-paths). [F-01](trust-boundaries.md#f-01), [C-12](inventory.md#c-12), [C-13](inventory.md#c-13) and [C-15](inventory.md#c-15).
2. **Preserve the database and matching keys.** Operators need [K-03](keys-and-recovery.md#k-03) to open retained data, [K-02](keys-and-recovery.md#k-02) for token continuity and [K-04](keys-and-recovery.md#k-04) to keep Direct trust. Preserve [K-08](keys-and-recovery.md#k-08) on each Edge host and independent [K-13](keys-and-recovery.md#k-13) access before recovery. Core can rotate its Direct signer, but operators must distribute the new pin. Core can also [rotate the field key offline](../../content/docs/operations/control-plane-recovery.md#rotate-the-field-encryption-key). Retain the matching key for each earlier backup and checkpoint. Check [managed update eligibility](keys-and-recovery.md#managed-update-eligibility) separately. [Continuity checks](keys-and-recovery.md#continuity).
3. **The next integrations have specific prerequisites.** Reuse scoped credentials and revision-checked resolution for Infisical and Doppler. Define SOPS key custody, host-file ownership and plaintext retention before introducing new copies. [Issue #223](migration.md#r-02) extends update and checkpoint validation to retained Stack files. Give any new encrypted snapshot fields equivalent coverage. [R-01](migration.md#r-01), [R-02](migration.md#r-02) and [R-03](migration.md#r-03).
4. **Separate channel evaluation from signing and stored data.** Citadel controls its builds, Agent formats, validation and recovery contracts. Proxy, browser, database, Docker, provider, signing service and issuer support must be verified independently. Core and Agent prefer hybrid TLS, and protocol 3 requires both Agent signatures. Check the [observed connection](migration.md#runtime-security-visibility) before drawing conclusions about a particular deployment. [Readiness and priorities](migration.md).

## Scope

Internal engineering assessment for [#211](https://github.com/Citadel-P/Citadel/issues/211) under [#210](https://github.com/Citadel-P/Citadel/issues/210), **2026-12-20**. Follow the published [operations guides](../../content/docs/operations/) for procedures.

- Follow-up review through `adc6363e` on 2026-12-21 covers [#223–#231](migration.md#current-requirements). The baseline and original test counts below describe the initial inventory.
- Originally assessed `main` at `d201ebdb2e73171365fe37397b3add40c21e088b`. Review began on `b6d728aaff6231a45130b963725f4d77c027bedc`. The checkout advanced during review. Both resolve to the identical tracked tree `f6ea4501b86d9aba3dd1b8b0a413fb547f5e8ae6`. No pre-existing local changes affected results.
- Five commits since the brief's [reference](https://github.com/Citadel-P/Citadel/commit/a01368cb48e78f68328f470d8e61cb009712951a). Includes binding fixture corrections, upgrade guidance, [version.json](../../../version.json) at 0.2.0, Viewer binding read access and stats, editor and development tooling changes. Treat binding metadata visibility separately from use and reveal rights. [generated/0003\_viewer\_binding\_read.sql](../../../src/infrastructure/database/generated/0003_viewer_binding_read.sql)
- One current Core, Agent and frontend build. Long-lived data, backups, Agent volumes and previously issued artifacts remain in scope. No mixed-build deployment assumption. Follow-up checks used isolated fixtures and [published image signatures](migration.md#release-and-license-signing). No customer installations or private operational data were examined.

## Five journeys

| Start here | Controls and custody | Decision |
|---|---|---|
| 1. [F-01](trust-boundaries.md#f-01) login through proxy, realtime and revocation | [C-04](inventory.md#c-04), [C-07](inventory.md#c-07), [C-10](inventory.md#c-10) · [K-01](keys-and-recovery.md#k-01), [K-02](keys-and-recovery.md#k-02), [K-05](keys-and-recovery.md#k-05) | [R-06](migration.md#r-06) |
| 2. [F-04](trust-boundaries.md#f-04) Vault/OpenBao or local Stack binding through [F-02](trust-boundaries.md#f-02) Direct or [F-03](trust-boundaries.md#f-03) Edge, then rollback | [C-14](inventory.md#c-14), [C-16](inventory.md#c-16), [C-17](inventory.md#c-17) · [K-03](keys-and-recovery.md#k-03), [K-04](keys-and-recovery.md#k-04), [K-08](keys-and-recovery.md#k-08), [K-10](keys-and-recovery.md#k-10) | [R-01](migration.md#r-01), [R-02](migration.md#r-02), [R-03](migration.md#r-03) |
| 3. [F-05](trust-boundaries.md#f-05) repository event, build, push and deploy with [F-06](trust-boundaries.md#f-06) trigger distinctions | [C-19](inventory.md#c-19), [C-20](inventory.md#c-20), [C-21](inventory.md#c-21) · [K-10](keys-and-recovery.md#k-10), [K-12](keys-and-recovery.md#k-12) | [R-07](migration.md#r-07), [R-11](migration.md#r-11) |
| 4. [F-07](trust-boundaries.md#f-07) remote workload backup versus [F-08](trust-boundaries.md#f-08) clean Core restore | [C-24](inventory.md#c-24), [C-25](inventory.md#c-25) · [K-03](keys-and-recovery.md#k-03), [K-09](keys-and-recovery.md#k-09), [K-13](keys-and-recovery.md#k-13) | [R-04](migration.md#r-04), [R-09](migration.md#r-09) |
| 5. [F-10](trust-boundaries.md#f-10) publication, verification, installation and interruption | [C-26](inventory.md#c-26) · [K-04](keys-and-recovery.md#k-04), [K-08](keys-and-recovery.md#k-08), [K-14](keys-and-recovery.md#k-14) | [R-10](migration.md#r-10), [R-11](migration.md#r-11) |

[Control inventory](inventory.md) lists mechanisms and dependencies. [Trust boundaries](trust-boundaries.md) follows actors and copies. [Keys and recovery](keys-and-recovery.md) identifies custodians and replacement dependencies. [Migration](migration.md) separates immediate requirements from coordination work.

## Coverage matrix

Each linked record includes implementation evidence. The dispositions describe the current owner and limit of each guarantee.

| Area | Disposition |
|---|---|
| Browser and frontend | [C-10](inventory.md#c-10), [C-11](inventory.md#c-11), [F-01](trust-boundaries.md#f-01), [F-09](trust-boundaries.md#f-09). Authorized browser sees plaintext. Draft, cookie and export lifetimes differ. |
| Core ingress | [C-01](inventory.md#c-01), [C-04](inventory.md#c-04), [C-29](inventory.md#c-29) and [profiles](trust-boundaries.md#runtime). Distinct listeners, proxy upstream and local probes. |
| Identity and authorization | [C-05](inventory.md#c-05) to [C-09](inventory.md#c-09), [F-01](trust-boundaries.md#f-01), [K-05](keys-and-recovery.md#k-05) to [K-07](keys-and-recovery.md#k-07). Local, OIDC, service and attempt identities have separate checks. Service-account tokens can have no expiry. |
| Agent communication | [C-12](inventory.md#c-12), [C-13](inventory.md#c-13), [F-02](trust-boundaries.md#f-02), [F-03](trust-boundaries.md#f-03). Direct and Edge support ordinary Platforms and pools. Restricted node execution is Edge-specific. |
| Docker and host | [C-18](inventory.md#c-18), [F-07](trust-boundaries.md#f-07), [F-09](trust-boundaries.md#f-09), [K-11](keys-and-recovery.md#k-11). Daemon, Swarm, helper and package authority follow host policy. |
| PostgreSQL | [C-15](inventory.md#c-15), [F-08](trust-boundaries.md#f-08), [K-09](keys-and-recovery.md#k-09). Packaged and external paths differ in reachability. SQLx and libpq have separate [transport and trust settings](trust-boundaries.md#database-connections). |
| Credentials and Bindings | [C-14](inventory.md#c-14), [C-16](inventory.md#c-16), [C-17](inventory.md#c-17), [F-04](trust-boundaries.md#f-04). Core owns encrypted fields, authorization, revision checks and resolution. Provider owns value history. |
| Workload lifecycle | [F-04](trust-boundaries.md#f-04), [F-05](trust-boundaries.md#f-05), [F-09](trust-boundaries.md#f-09). Imported, edited, copied or Git material can outlive an apply and can reappear at rollback. |
| Git, registries, HTTP clients | [C-02](inventory.md#c-02), [C-19](inventory.md#c-19), [C-21](inventory.md#c-21), [C-29](inventory.md#c-29) and [F-05](trust-boundaries.md#f-05). CLI, daemon and Rust clients have distinct trust settings. |
| Automation and external delivery | [C-20](inventory.md#c-20), [C-22](inventory.md#c-22), [C-23](inventory.md#c-23), [F-06](trust-boundaries.md#f-06). Sender, run-as principal and destination identity differ. |
| Backups and recovery | [C-24](inventory.md#c-24), [C-25](inventory.md#c-25), [F-07](trust-boundaries.md#f-07), [F-08](trust-boundaries.md#f-08) and [continuity](keys-and-recovery.md#continuity). Distinguish workload storage, dumps, exported bundles and local checkpoints. |
| Software distribution | [C-26](inventory.md#c-26), [F-10](trust-boundaries.md#f-10), [K-14](keys-and-recovery.md#k-14). Managed target checks differ from bootstrap, helper and manual image selection. |
| Offline licensing | [C-27](inventory.md#c-27), [F-11](trust-boundaries.md#f-11), [K-15](keys-and-recovery.md#k-15). Verifier and lifecycle are in Core. Issuer is external. |
| Infrastructure and observability | [C-03](inventory.md#c-03), [C-28](inventory.md#c-28), [F-09](trust-boundaries.md#f-09), [R-07](migration.md#r-07). Separate secret generation, comparison, logs, diagnostics, support copies and persistent history. |

## Workspace reconciliation

All 37 members of [Cargo.toml:3](../../../Cargo.toml#L3) are grouped by their role. Package names below omit the `citadel-` prefix except for `xtask`, which uses its literal name.

| Members | Implementation or inherited controls |
|---|---|
| `server`, `agent`, `agent-auth`, `tls` | Composition, TLS provider selection, listeners, authentication, process and worker boundaries in [F-01](trust-boundaries.md#f-01) to [F-03](trust-boundaries.md#f-03) and [F-08](trust-boundaries.md#f-08) to [F-11](trust-boundaries.md#f-11). |
| `identity`, `instance`, `licensing` | [C-05](inventory.md#c-05) to [C-09](inventory.md#c-09) and [C-27](inventory.md#c-27). Policy, sessions, deployment defaults and offline entitlements. |
| `primitives`, `execution`, `activities` | [C-03](inventory.md#c-03), [C-20](inventory.md#c-20), [C-28](inventory.md#c-28), [F-09](trust-boundaries.md#f-09). Shared helpers, redaction, claims and event retention. |
| `credentials`, `bindings` | [C-14](inventory.md#c-14), [C-16](inventory.md#c-16), [C-17](inventory.md#c-17) and [K-10](keys-and-recovery.md#k-10). Scope, grants and provider interfaces. |
| `deployments`, `stacks`, `swarm-services`, `resource-copies` | [F-04](trust-boundaries.md#f-04). Workload authorization, reference, revision, copy and apply rules. |
| `git`, `registries`, `builds` | [F-05](trust-boundaries.md#f-05). Git client, registry access, build inputs, pool and publication authority. |
| `alerts`, `scripts`, `backups`, `updates`, `platforms` | [F-02](trust-boundaries.md#f-02), [F-03](trust-boundaries.md#f-03), [F-06](trust-boundaries.md#f-06) to [F-10](trust-boundaries.md#f-10). Operation-specific authority and durable lifecycle. |
| `dashboards`, `discovery`, `tags` | Shared access and query paths. No independent cryptographic mechanism identified in [src/sources.rs](../../../src/features/dashboards/src/sources.rs), [src/search.rs](../../../src/features/discovery/src/search.rs) or [src/repository.rs](../../../src/features/tags/src/repository.rs). |
| `adapters`, `database` | Concrete protectors, connectors, SQL, migrations and external tools. [C-01](inventory.md#c-01) to [C-03](inventory.md#c-03), [C-14](inventory.md#c-14) to [C-17](inventory.md#c-17) and [F-08](trust-boundaries.md#f-08). |
| `contracts`, `docker-api`, `docker` | [contracts/proto](../../../src/infrastructure/contracts/proto) and [apis/configuration.rs](../../../src/infrastructure/docker-api/src/apis/configuration.rs) describe wire shapes. [F-02](trust-boundaries.md#f-02), [F-03](trust-boundaries.md#f-03) and [C-18](inventory.md#c-18) identify actual clients. |
| `processes`, `runtime`, `scripts-runtime`, `volume-helper` | [processes/src](../../../src/infrastructure/processes/src), [runtime/src](../../../src/infrastructure/runtime/src), [F-06](trust-boundaries.md#f-06) and [F-09](trust-boundaries.md#f-09). Process limits, cancellation, script sandbox and privileged file handling inherit caller authority. |
| `xtask` | [xtask/src](../../../src/tools/xtask/src) supplies development and generation tooling, outside deployed login and Agent paths. |

| Other inputs | Disposition |
|---|---|
| [frontend/package.json](../../../src/frontend/package.json), [sdk/client.js](../../../src/infrastructure/scripts/sdk/client.js) | Browser application and packaged script SDK use different clients and identities. [C-10](inventory.md#c-10), [C-11](inventory.md#c-11), [C-22](inventory.md#c-22). |
| [docs/package.json](../../../docs/package.json), [e2e/package.json](../../../test/e2e/package.json), [test/README.md](../../../test/README.md) | Published docs tooling, screenshots and browser fixtures are development or test consumers. Their dependencies do not establish production cryptography. Protect test captures independently. |
| [deploy](../../../deploy), [.devcontainer](../../../.devcontainer), [tools/dev](../../../src/tools/dev), [tools/schema](../../../src/tools/schema) | Installation, local and measurement profiles, development containers and database tooling use their own environment and host trust. See [runtime profiles](trust-boundaries.md#runtime). |
| [Dockerfile](../../../Dockerfile), [Dockerfile.agent](../../../Dockerfile.agent), [tools/build](../../../src/tools/build), [tools/container](../../../src/tools/container), [tools/release](../../../src/tools/release) | Container builds, runtime tools, installer inputs and publication tooling. [F-10](trust-boundaries.md#f-10). |
| [workflows/ci.yml](../../../.github/workflows/ci.yml), [workflows/agent.yml](../../../.github/workflows/agent.yml), [workflows/docs.yml](../../../.github/workflows/docs.yml), [workflows/advisories.yml](../../../.github/workflows/advisories.yml) | CI and Agent candidate checks participate in build and release. Docs and advisory workflows have separate automation authority. Neither establishes runtime verification. |

## Method

The evidence hierarchy follows [AGENTS.md](../../../AGENTS.md), [docs/ARCHITECTURE.md](../../../docs/ARCHITECTURE.md), [docs/DEVELOPMENT.md](../../../docs/DEVELOPMENT.md), [docs/agent-protocol.md](../../../docs/agent-protocol.md), [docs/release-publication.md](../../../docs/release-publication.md) and [test/README.md](../../../test/README.md). Trace each caller through composition to the actual adapter, receiver, stored representation and later reader. Compare the operator path with those implementation choices. Repository links are relative to this directory. Line references refer to the tree above.

- **Implementation** is the default for linked code, manifests and resolved dependency sources. It establishes a code path or default.
- **Tested** means the specific behavior had an isolated fixture in the selected runs below. It does not imply a deployed control.
- **Documented only** applies to procedures and third-party contracts when no execution evidence is cited, including clean-host recovery.
- **Operator-dependent** covers actual settings, host and network isolation, private mounts, peers, trust stores and artifact custody.
- **Unknown** marks missing evidence. The questions below describe how to resolve it.

Inspect normal dependency features separately for each root on Linux with the pinned Rust 1.99.1 toolchain. Compare [Cargo.lock](../../../Cargo.lock) and manifest features with actual client construction. The dev, test and optimized release profiles are defined in [Cargo.toml:106](../../../Cargo.toml#L106). Packaging targets linux/amd64 and linux/arm64. This review used the local Linux test profile and inspected packaging without rebuilding the release images.

```sh
for package in citadel-server citadel-agent citadel-adapters
do
  cargo tree --locked --offline -p "$package" -e normal -f '{p} {f}' --prefix none
done
```

For example, [contracts/Cargo.toml](../../../src/infrastructure/contracts/Cargo.toml) uses vendored protoc and generators at build time and SHA-2 for development tests. Runtime application hashing has separate callers. Docker build package selection, developer tools, SDK, browser Web Crypto and external binaries are outside the Rust provider graph. The [provider record](inventory.md#dependency-evidence) identifies versioned source locations.

## Verification

The original assessment ran synthetic tests with `SQLX_OFFLINE=true` and `cargo test --locked --offline -p PACKAGE --lib -- FILTERS` for Rust. SQLx offline metadata does not isolate a live database. These filters select unit and isolated mock paths. Repeated subsets are counted once.

| Scope and selectors | Result |
|---|---|
| `citadel-adapters` · `security::identity::`, `security::licensing::`, `connectors::agent::client::key_rotation_tests::`, `connectors::vault::`, `external::backups::system_recovery::`, `external::updates::recovery_keys::` | 38 passed with `umask 077`, 1 ignored. Includes stored-format fixtures, authority, URL handling, tool arguments and private key checks. |
| `citadel-agent` · `direct::auth::`, `edge::swarm_policy::` and [edge/tests.rs](../../../src/agent/src/edge/tests.rs) names beginning with concurrent_key, token_changes, invalid_acceptance, enrollment_heartbeat, identity_write, rejected_hello or state_survives | 23 passed. Direct opening verification, node restrictions, enrollment and reconnect. |
| `citadel-git` · `webhook` in [repositories/webhooks.rs](../../../src/features/git/src/repositories/webhooks.rs) | 7 passed. Provider formats, events and repository identity. |
| `npm --prefix src/frontend run test:run --` with [form/form.draft.test.tsx](../../../src/frontend/src/features/stacks/form/form.draft.test.tsx), [lib/form-drafts.test.ts](../../../src/frontend/src/lib/form-drafts.test.ts) and [form/form.test.tsx](../../../src/frontend/src/features/credentials/form/form.test.tsx) relative to the frontend package | 82 passed across three files. |

**Fixture sensitivity.** Two adapter key-reader cases initially failed with `umask 0002`. The fixture creates the Agent directory with inherited permissions. The production reader rejects a group-writable ancestor. The same selection passed with private creation permissions and unchanged tests. The ignored case explicitly requires root with fresh tmpfs at `/app/data` in a disposable container. [recovery\_keys/tests.rs:16](../../../src/infrastructure/adapters/src/external/updates/recovery_keys/tests.rs#L16) [updates/files.rs:89](../../../src/infrastructure/adapters/src/external/updates/files.rs#L89) [recovery\_keys/tests.rs:150](../../../src/infrastructure/adapters/src/external/updates/recovery_keys/tests.rs#L150)

The selected suites total **150 passed and one ignored**. Published documentation validation covers the operator site. The five internal files were also checked separately for relative targets, source line ranges, record IDs, workspace coverage, Markdown tables, Mermaid parsing, whitespace and sensitive material.

## Open evidence and review triggers

| Unknown | Evidence needed and when to revisit |
|---|---|
| Effective handshake, certificate, proxy, database and listener behavior | Isolated profile tests with redacted negotiation and certificate outcomes. Revisit after feature, root-store, TLS library, proxy or image changes. [R-06](migration.md#r-06), [R-08](migration.md#r-08) and [R-12](migration.md#r-12). See [runtime security visibility](migration.md#runtime-security-visibility) for the evidence shown by Core. |
| Complete recovery and old-data readability | Disposable installation exercises covering external keys, retained revisions, interrupted updates and restored authority. Repeat after any new encrypted field, bundle or key-source change. [R-02](migration.md#r-02), [R-04](migration.md#r-04), [R-09](migration.md#r-09). |
| Retention outside Core, including diagnostics and support exports | Map actual export path, ACL, retention and deletion at operator and recipient. Revisit when adding providers, execution paths or destinations. [F-09](trust-boundaries.md#f-09), [R-07](migration.md#r-07). |
| Issuer practices, offline verification horizon and packaged tool versions | Obtain published service policies, release provenance and isolated verifier results for the required retention period. Revisit before a signing identity, distribution or licensing change. [R-10](migration.md#r-10), [R-11](migration.md#r-11). |

The original assessment used isolated fixtures and did not exercise a live deployment. The [#223 follow-up](migration.md#r-02) used disposable PostgreSQL 19 databases for update acceptance, checkpoint recovery and standalone system restore. The [PostgreSQL TLS fixture](../../../src/infrastructure/adapters/src/external/backups/system_recovery/parity_tests.rs) exercises private CA trust, hostname mismatch and required client certificates. The system recovery fixture ran with mutual TLS and with the default local connection settings. These tests cover the database adapters. Full installation recovery and live provider access remain unverified.
