# Application updates and recovery

A published release, an eligible installation and a completed update are three
different facts. This specification covers managed Core, Agent and database
updates. For release production see [publication](../release-publication.md).
For operator actions use [upgrade and rollback](../content/docs/operations/upgrade-and-rollback.mdx).

## From discovery to execution

1. **Register the installation.** Bind the ordered Compose inputs, configuration,
   daemon, storage and key identities to the installation. A change to these
   inputs can invalidate a review even when the version is unchanged.
   [Registration](../../src/infrastructure/adapters/src/external/updates/registration.rs)
   must preserve evidence of interrupted work.
2. **Inspect the candidate.** Verify publication, signatures and immutable
   image identity before running even an inspection command from the target.
   Check architecture, channel, protocol compatibility and the installed
   migration prefix. A version comparison cannot establish eligibility.
3. **Review and approve.** The [installation coordinator](../../src/features/updates/src/service/installation/coordinator.rs)
   produces a short-lived plan. Recheck the actor and source at approval.
   Once the operation is recorded, an authorized retry by the same actor with
   the same plan and request key returns it. A concurrent approval can still
   encounter a busy coordinator. Reusing the key for another plan conflicts.
   A dropped HTTP response must not launch another helper.
4. **Transfer ownership.** A supervised worker claims the operation. For Core
   replacement, the independent helper acknowledges the operation and Core
   imports its [journal](../../src/infrastructure/adapters/src/external/updates/journal.rs).
   Close admission and [drain work](../../src/features/updates/src/service/drain/coordinator.rs),
   including remote reservations, before authorizing shutdown.
5. **Replace and verify.** Record intent before mutation. Keep the installation
   lock, checkpoint and operation identity through replacement. The replacement
   Core checks retained ownership before ordinary migrations. On success,
   a committed target receipt and completed cleanup determine when maintenance
   can end.

## Component boundaries

| Operation | Scope |
| --- | --- |
| Core | Replaces Core and applies compatible Citadel schema migrations. Keeps the PostgreSQL engine image. |
| Agent | Uses the official image matching the running Core. Groups aliases of one installation, processes targets serially and verifies the authenticated connection, image and version. A managed Swarm node-agent service is one target. |
| PostgreSQL | Separate administrator review for a qualified minor transition on a supported registered PostgreSQL 19 installation. External databases and major conversions are outside this executor. |

Manual Agent updates can run while Core is current. Scheduled Core and Agent
updates require [Automated Operations](authorization-and-licensing.md).
A combined occurrence resumes its recorded Agent
selection only after verified Core cleanup and another entitlement check.
An unavailable target can be skipped. An installation failure stops later
targets and leaves an already completed Core update in place. See
[Agent replacement](../agent-protocol.md#central-agent-replacement).

## Recovery decisions

The [Core update state machine](../../src/features/updates/src/model/operations.rs)
allows postponement during preparation or drain. Once replacement starts,
the only forward path to success goes through verification. An unsuccessful
replacement or verification enters `RecoveryRequired`. That phase is terminal
for the attempt and can still block new work.

| Evidence | Decision |
| --- | --- |
| Browser disconnected | Reconcile the recorded operation on reconnect. Keep the last confirmed phase while status is unavailable. |
| Helper stopped before shutdown | Verify the original installation is unchanged and the helper can no longer mutate it before releasing ownership. Exit status alone is insufficient. |
| Target committed, cleanup interrupted | Validate the receipt for the exact operation and resume cleanup. Do not repeat replacement or migrations. |
| Shutdown, helper activity or target identity uncertain | Retain maintenance ownership, journal, checkpoint, images and helper evidence for [operator recovery](../content/docs/operations/upgrade-and-rollback.mdx#rollback). |

A failed phase and a released maintenance lock are separate facts.
Citadel does not automatically roll back a migrated database. Reverting an
image alone can leave it incompatible with retained state. A recovery that
restores data also needs the matching [keys and database](backups.md).

## Regression coverage

- [Inspection](../../src/features/updates/src/service/inspection/tests.rs) checks artifact trust before execution.
- [Approval](../../src/features/updates/src/service/installation/tests.rs) and [drain tests](../../src/features/updates/src/service/drain/tests.rs) cover changed inputs, lost responses and retained reservations.
- [Agent coordination](../../src/features/updates/src/service/agents/tests.rs) covers combined schedules, restart and cleanup retries.
- [Journal tests](../../src/infrastructure/adapters/tests/instance_update_journal.rs) cover exclusive access, private state and input drift.
