# Durable operations and recovery

A browser can stop watching an operation without cancelling the work. Once
Core accepts durable work, the responsible service must be able to account for
its result after a lost response, a worker shutdown or a Core restart.

## Identify what owns the result

| Question | Evidence |
| --- | --- |
| Who may finish this operation? | The persisted claim and its resource version or attempt identity. |
| Did the external action happen? | A confirmed execution result or operation-specific evidence from the original runtime. |
| Can another attempt use the same capacity? | The admission and cleanup records for that attempt. A terminal user-visible state alone may be insufficient. |
| What did the user see? | Progress, Activities and diagnostics. Losing a progress stream says nothing about the runtime result. |

Core holds one background-job lease per database. PostgreSQL notifications
wake workers. Startup scans and bounded fallback checks recover missed wakeups.
Each worker still has to claim eligible work in the database. See
[worker recovery](../../src/server/src/workers/recovery.rs) and the
[execution rules](../ARCHITECTURE.md#execution-and-recovery).

## Deployment Apply as a reference

The [Apply service](../../src/features/deployments/src/service/apply.rs)
uses [versioned claims](../../src/infrastructure/adapters/src/persistence/postgres/deployments/claims.rs).
It validates the replacement and resolves required inputs before removing the
previous container. If a provider rejects a required secret at this point, the
old container can remain healthy while the latest Apply is recorded as failed.
A later failure after removal has different consequences.

| Interruption | Required outcome |
| --- | --- |
| Task admission fails | Release the claim without starting Docker work. |
| The caller drops progress | The owned task continues. |
| Docker succeeds but completion persistence fails | Retry saving the known result. If it cannot be saved, retain the claim for reconciliation. Do not execute Apply again. |
| Apply times out or is cancelled during shutdown | Leave the uncertain outcome for the [reconciliation worker](../../src/server/src/workers/deployments.rs). |
| The runtime cannot be reached during reconciliation | Keep the claim. An unavailable observation differs from a successful lookup that found no matching container. |

Reconciliation checks the claimed revision and requested runtime state.
An intentionally stopped replacement must also pass verification of its
protections. An error reaching the verifier leaves the claim pending.
A definitive rejection, missing container or mismatched state fails the claim.
A verified match can complete it. Ordinary health events cannot finalize Apply.

## Queued attempts and external helpers

Builds, Scripts, Backups and Restores have their own attempt records. Pin the
inputs and intended dispatch before external submission. Keep tracking capacity
separate from execution capacity. When multiple targets alias a daemon, enforce
admission against its canonical identity and authenticated authority.

For helpers, record creation intent before create and the confirmed identity
before start. A timeout, expired lease or missing reservation cannot prove that
a helper stopped. Retain ownership through cancellation and cleanup. Recovery
must check the original target and attempt even if someone edited the resource
in the meantime. An audited administrator acknowledgment and an authenticated
cleanup receipt are different evidence.

[Completion retries](../../src/features/execution/src/completion.rs) only
persist a result already obtained. The [backup completion policy](../../src/features/backups/src/service/completion.rs)
retries timeouts and storage errors, then stops retrying on shutdown.
Publish terminal progress after persistence.
[Restore](backups.md) and [Core replacement](application-updates.md)
have additional recovery rules because retrying their external effects can
overwrite data or replace a running installation.

## Regression coverage

- [Deployment service tests](../../src/features/deployments/src/service/tests.rs) cover disconnected callers, rejected admission, preflight failure, completion retries and stale claims.
- [Backup admission](../../src/infrastructure/adapters/tests/backup_execution/admission.rs) and [completion tests](../../src/infrastructure/adapters/tests/backup_execution/completion.rs) exercise contention, recovery and failed result writes.
