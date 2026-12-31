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

## Following an attempt in the app shell

The Operations provider owns the live stream across page changes. Opening
details attaches a view. Only the original start action submits a mutation.
Backups, restores, Builds, Scripts and workload copies retain their native IDs.
Script summary reads omit code and logs. Detail views fetch logs on demand.
The tab stores up to 100 actor-scoped references and their minimized and
pinned flags without names, commands, arguments, credentials or logs.
Denied or missing reads remove the entry.
Opening the list reads local state. Minimizing keeps the stream owner mounted
and preserves its output while a compact card shows progress. Hiding the
card and closing the detail never request cancellation. Following a saved
attempt starts with an authorized read. Native run and receipt snapshots
replace in-flight reads. Core reads the exact receipt on a relevant change
and sends it over the [realtime group](realtime.md#choose-the-owner-of-the-data).
A single fallback timer covers disconnected groups, read errors and the
pull deadline. Reconnect rechecks access, including completed attempts.
Active attempts and unacknowledged failures take priority over completed
history at the storage limit.

For Deployment Apply, Stack deploy and rollback, the claim transaction creates
an operation receipt keyed by resource and admission version. A Stack
timeout advances the recovery claim version in the same transaction, keeping
the original receipt ID and rollback kind. Git resolution updates the receipt
when it advances the applying release. Settlement records
the exact activity and release in the result transaction. Manual pulls have
their own attempt UUID. Core drains progress independently of the HTTP body
and registers success in the image inventory transaction. A lost response
never authorizes a retry. A pull still unsettled after its ten-minute execution
deadline is unconfirmed. The server retains receipts for 90 days.

The stream returns `x-citadel-operation-id` for these receipts. Backup,
restore and Script streams use the same header for the native run ID so
a disconnect before the first progress frame is recoverable. The private
`GET /api/v1/operations/{id}` requires the initiating actor and current read
access. The receipt is for observation only. Durable recovery still uses
the original claim and resource version.

### Operation output

Core records progress for Stack deploy and rollback, Deployment apply and
manual image pull under the receipt ID captured at admission. The job owns
the writer across browser disconnects. The [writer](../../src/features/activities/src/operation_logs.rs)
masks sensitive diagnostics before storage, limits each entry to 4 KiB
and budgets 5 MiB per attempt including an allowance for metadata.
A separate drain joined by the owning task writes batches of up to 32 entries
within 500 ms of collecting the first entry or on channel closure. The bounded
queue and byte budget reserve room for an omission notice and a terminal entry.
Truncation propagates to subsequent rows. Stack and Deployment progress channels
reserve their last slot for completion. An ambiguous write stops recording
without replaying the batch or changing the operation result. Image pulls save
selected milestones and the final diagnostic.

Core records the current stage with each entry. Policy findings have their own
kind and warning severity. A terminal diagnostic describes the executor's
last observation. If the receipt is still pending after a stream error, the
app continues following the claim through recovery. Only the receipt determines
the recovered result.

The private `GET /api/v1/operations` projects receipts, native runs, copies
and recorded Swarm actions from their existing stores. The receipt scope and
recovery status are shared with the single-attempt read. Script, Build and
Backup Policy read grants apply to their runs. Copies require the initiating
actor and source read access. Swarm actions link to the authorized event and
make no rollout or duration claim. Filter and count authorized rows in the
same statement before paging by time, kind and ID. The default page size is
25 and the maximum is 200. Time bounds are inclusive at the start and
exclusive at the end. A history link conveys no authority.

The private `GET /api/v1/operations/{id}/logs` shares the receipt's SQL
authorization scope. It returns up to 64 entries in ascending sequence order,
starting with the newest page. Pass the earliest loaded sequence as the
exclusive `before` cursor. Search and export can request the complete bounded
history with `all=true`, which is mutually exclusive with `before`. HTTP refreshes
and realtime snapshots merge by sequence. A gap on reconnect triggers a full
read. Without a live log group, an open sheet checks for a missing final entry
for up to two minutes after settlement. Reads exclude output older than 30 days,
and the maintenance sweep removes expired rows in batches. Older receipts can have
empty logs. Selecting an operation opens its output first. The activity
is a separate authorized read on explicit request. Native run logs keep
their existing access rules and retention.

Regression coverage lives in the [panel tests](../../src/frontend/src/layout/operations/operations.test.tsx),
[Stack recovery tests](../../src/infrastructure/adapters/tests/stack_persistence.rs),
[activity HTTP tests](../../src/server/tests/activities_http.rs) and
[image route tests](../../src/server/src/api/routes/platforms/images.rs).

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
