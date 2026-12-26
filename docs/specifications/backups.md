# Backups and restoration

A policy describes what to protect. A run records one attempt. Each storage
target in a workload run has its own item, outcome and snapshot metadata.
Recovery depends on an available snapshot for the intended item and access to
its repository. A successful transfer percentage alone cannot establish either.

## From policy to snapshot

1. **Select the source and repository.** The first successful run locks both
   identities. While the policy is idle, the [edit guard](../../src/features/backups/src/policies/patch.rs)
   allows retention and schedule changes and correction of volume consistency
   to Live. A workload policy still resolves current storage at execution time.
2. **Queue an occurrence.** Community supports manual runs and cron schedules
   using an authorized User. Service Account execution and webhook automation
   require their respective [paid capabilities](authorization-and-licensing.md).
   The [schedule entry points](../../src/features/backups/src/service/scheduling.rs)
   distinguish these triggers.
3. **Prevent duplicate scheduling.** For a scheduled run, the [queue transaction](../../src/infrastructure/adapters/src/persistence/postgres/backups/runs.rs)
   locks the policy and repository, checks the due minute in the configured
   time zone, the idle state and the last accepted minute. It records the
   queued run, policy ownership and consumed minute together. Another worker
   seeing the same minute cannot queue it a second time.
4. **Plan against live resources.** The [backup service](../../src/features/backups/src/service/backups.rs)
   checks authorization for the claim and resolved plan. Acquire source leases
   as a set and renew them with the repository lease. Competing work cannot
   proceed on the strength of a partial reservation. If [lease renewal](../../src/features/backups/src/service/leases.rs)
   detects lost ownership, cancel execution and wait for cleanup.
5. **Execute and record outcomes.** Helpers read workload storage on the target
   daemon. For S3, the helper must reach the bucket from that host. The
   [executor](../../src/infrastructure/adapters/src/external/backups/restic.rs)
   stops on an item failure. Earlier items can have snapshot IDs, but Citadel
   cannot restore them from a failed run. A retention failure after all items
   succeed yields success with warnings. Retention operates on policy runs.
   Repository prune reclaims unreferenced data separately.

## What the snapshot covers

| Source | Recovery boundary |
| --- | --- |
| Standalone volume or supported bind mount | Live files. Citadel does not stop writers or produce an application database dump. Arrange application consistency separately. |
| Managed workload | Eligible volumes and bind mounts discovered by the [source planner](../../src/infrastructure/adapters/src/persistence/postgres/backups/source_planner/). A container's writable layer is outside this backup. |
| Swarm workload | Require stable running Tasks, coverage of the exact Nodes and reachable S3 storage. Equal volume names on two Nodes identify distinct data. A local volume with driver options is unsupported. |
| Citadel system | The control-plane database dump and selected recovery material. Externally managed keys require independent custody. Use [offline recovery](../content/docs/operations/control-plane-recovery.md). |

## Restoring a selected item

For a workload or storage restore, require Execute and Restore on the policy
and Write on the target Platform. [Restore admission](../../src/infrastructure/adapters/src/persistence/postgres/backups/restores.rs)
requires an available snapshot from a run that succeeded, with or without
warnings. Select an item explicitly for a multi-item run. A single item is
selected automatically. The selected item must belong to that run, have
succeeded and carry a snapshot ID. Restore volumes to volumes and bind mounts
to host paths. The queue transaction locks the repository, rechecks
availability and rejects a conflicting backup lease for the same policy.

The [restore service](../../src/features/backups/src/service/restores.rs)
rechecks authorization at execution. A Core filesystem repository is local.
A Platform filesystem repository stays on its owning Standalone Platform.
S3 allows a different eligible target to fetch the snapshot.

| Destination | Required behavior |
| --- | --- |
| New Docker volume | Verify [restore ownership](../../src/infrastructure/adapters/src/external/backups/restore_storage.rs) before writing. Retain a partial destination for inspection. Never adopt a conflicting volume by name. |
| Existing Standalone volume | Require explicit overwrite and verify the volume is unused, including by stopped containers. Files absent from the snapshot are removed. |
| Swarm volume | Require a new named volume on an explicit current Node. The restore does not attach it to a workload. |
| Host file or directory | Require an existing destination of the same kind. Files and nonempty directories require overwrite approval. Directory restore merges contents and leaves unrelated files in place. Copying can fail partway through. |

An interrupted restore can leave both an uncertain helper and partial data.
[Reconcile the original attempt](durable-operations.md) before considering
another restore. Keep independent access to the repository password, including
after [provider rotation](secret-bindings.md). Verify recovered data with an
isolated application as described in the [operator guide](../content/docs/resources/backups.md).

## Regression coverage

[Execution tests](../../src/infrastructure/adapters/tests/backup_execution.rs)
cover run ownership and persistence. The Restic acceptance suite exercises
[volume ownership](../../src/infrastructure/adapters/tests/backup_restic_acceptance/restore_ownership.rs),
[bind mounts](../../src/infrastructure/adapters/tests/backup_restic_acceptance/bind_mount.rs)
and [multiple nodes](../../src/infrastructure/adapters/tests/backup_restic_acceptance/multinode.rs).
