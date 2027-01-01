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

## Manual workflow runs

The built-in Back up and deploy workflow accepts a request UUID and the
Stack and policy IDs, their selected row versions and optional rule IDs
for success, failure, cancellation and unconfirmed outcomes. A
repeated key for the same actor, targets and versions returns the existing
record during retention, even after the native claim advanced a version.
The [history query](../../src/infrastructure/adapters/src/persistence/postgres/workflows/runs.rs)
returns up to 100 runs for one enabled owner. It reads active and completed
runs separately, applying Stack, policy, Script, event source and Deployment
visibility checks before each limit. Active runs come first. Both groups
sort by start time and then run ID, descending. This lets PostgreSQL use
the actor history index without sorting all retained runs. Exact run ID,
active Stack and combined lookups use direct predicates so generic prepared
plans can use the primary key or active Stack index. These lookups apply
the same access checks even for records outside the recent page.

The workflow catalog projects metadata, trigger settings and step count
without transferring the graph or alert configuration. The optional
`stackId` and `deploymentId` filters are mutually exclusive. For each
definition the history index supplies the latest visible run across
revisions, ordered by start time and run ID. Check the targets of the
saved run independently of the current definition. Group resource and
role grants so PostgreSQL can reuse grant lookups across rows. A change in targets
can leave the definition visible while an older revision is inaccessible.

The Runs tab supplies `definitionId` to apply the workflow filter before
limiting results to 100 across revisions. It uses the same visibility checks
as the recent list. The [definition store](../../src/infrastructure/adapters/src/persistence/postgres/workflows/definitions.rs)
commits tag links and a personal create, update or delete activity with the
revision change. Activities record the revision without copying the graph.
The [run store](../../src/infrastructure/adapters/src/persistence/postgres/workflows/runs.rs)
records one personal activity for a succeeded, failed, cancelled or
unconfirmed run in the same transaction that sets its finish time. Only
the winning versioned update writes the event. Progress and subsequent
alert processing write no run activity. The event uses the definition
ID, name and revision captured at start, even after edits or deletion.
One-time runs use their run ID and omit the revision. The link opens
the exact run through the usual target access checks.

Tags are catalog metadata and stay outside execution plans and start retries.
The history index orders runs by owner, definition, start time and run ID.
A header patch requires the same owner and target visibility as a detail read.
It validates metadata and compares the stored version without rechecking
execution readiness. Graph saves and run admission check native targets.
Stack workflows require enabled backup workers at admission and again before
claiming a backup. Replaying a committed request still returns the original run.

A partial unique index admits one active run per Stack. Core reloads the initiating identity and checks the
native permissions at dispatch. Each step has one attempt.

Personal definitions use an ordered [typed node list](../../src/features/workflows/src/definition.rs).
Manual start is implicit. [Graph validation](../../src/features/workflows/src/graph.rs)
requires unique action IDs and dependencies on earlier actions. Empty
dependencies indicate a root. An absent graph implies a sequential path.
Parallelism defaults to four with a limit of eight. Each pair of identical
Scripts must be ordered by dependency. A successful dependency chain
must connect Stack backup, deployment and verification. Validation simulates
the success path and rejects a join that would skip verification after a
successful deployment by waiting for a skipped failure handler. The health delay
budget applies to the longest path from deployment to verification.
Mandatory delays across branches must also fit within five minutes times
the slot count. This is a lower bound. Execution time and contention
can still exhaust the window. Independent prerequisites of verification
finish before deployment, including prerequisites of intermediate joins.
If a failed or skipped prerequisite makes success on the verification
path impossible, skip deployment and resolve downstream conditions.
An intermediate Always step can still succeed after a failed dependency.
Ready verification steps and actions on
the verification path take priority over unrelated waiting work.
[Automatic starts](gitops-and-automation.md#workflow-triggers) consume
a pending request atomically with the run insert. Optional coordinates include Start and one entry per action.
Core validates the path and position bounds separately. Positions have
no execution semantics. A definition needs 1–32 actions including at
least one backup, Script or Deployment. Only a definition with a backup
has a Stack and policy. Stack Apply still requires one preceding backup
and one subsequent health verification. Scripts, Deployments and delays
can be interleaved. Admission locks the saved definition and checks for
unfinished snapshots by definition ID across all revisions. Changing or
removing a Stack cannot start a second run while the first is active.
Without a Stack, both target IDs and versions are omitted on start and a
partial unique index also enforces one active run per definition.
Per-node access and native claims still apply.
The one-off path always requires both target IDs and versions. The five-minute health budget
starts at the Stack receipt. The editor and Core reject combined delays
that consume the full budget before verification. Core checks the remaining
time before each intervening step, including after a restart. It reconciles
a claimed child even when the deadline has passed. Stack health and revision
are checked again at the backup step. Writes check owner and revision. An exact save retry
returns the existing revision. Deletion discards the saved settings and
retains an owner, ID and revision marker so a delayed create cannot reuse
the deleted identity. Admission checks
the saved revision and targets, locks the definition and copies it with
additional target versions into the run. Editing or deleting it cannot
redirect an accepted run. A saved request key also binds to the definition
ID and revision.

The [workflow worker](../../src/server/src/workers/workflows.rs) owns
up to four run controllers under Core's single background lease. Trigger
admission runs independently. Each controller holds an admission permit
through completion. Due selection and deadline calculation exclude its run
ID until the controller returns, including when a cancellation or a child
completion wakes that run. Read the head of each indexed queue separately
for active runs and pending alert evaluations. Reserve the earlier due
item atomically, skipping locked rows. Shutdown drains accepted work.

Only the persisted node index can admit a new action. During reconciliation
Core checks running siblings before choosing the next action, skipping
delays whose deadlines are still in the future. Read-only observations
share the identity, Stack and trigger checks within one pass. Each native
target still requires its own access check. One
versioned save commits the visible changes together. Idle observations
reserve one fallback check per run, without rewriting the plan or rotating
the persisted cursor. The earliest pending delay can shorten the five-second
fallback. Committed Script notifications still wake the run immediately.
[Dispatch](../../src/features/workflows/src/dispatch.rs) persists per-action
state, timestamps and deadlines in the plan under the run revision.
Only the step array changes on a dispatch save. The linked Script
transaction owns advancement of any repeated Script revision. An early
wake-up preserves a delay's original deadline. Native
children execute independently. A join waits for every direct predecessor.
Success requires all succeeded, Failure requires at least one failure,
and Always accepts skips. Unmatched steps are skipped transitively.
Failure handlers cannot change a failed outcome to success. Unknown
outcomes, cancellation and authorization loss prevent new dispatches while
existing child claims settle. Permission loss records one denial when
needed and skips blocked steps. Interrupted backups and Scripts have an
unconfirmed outcome. Script recovery and settlement persist uncertainty
when Core loses a running attempt or executor cleanup remains unconfirmed.
Later cleanup cannot turn this into a confirmed failure. Only a terminal parent selects an alert. When a successful run
skips conditional steps, the alert counts successes and skips separately.
Existing active runs without step state retain their original linear cursor.
Delays persist a deadline and use the existing due queue. Cancellation wakes
the worker. Script queue admission and versioned Deployment Apply record
their native operation ID by node index in the same transaction. Each
checks the target, pinned revision, current grants, actor, current step
and cancellation flag before commit. A busy Script rolls back workflow
admission without creating an unrelated rejected run.
Core observes already accepted children to completion, including after
permission loss. Missing receipts stop the workflow as unconfirmed.
New claims require the native Execute or Apply permission. Script code and
arguments stay in Script storage. Each Deployment may occur once.

Repeated Script steps share one initial revision and have separate child
IDs and logs. A native queue, start, deferral or release transaction can
[advance the expected revision](../../src/infrastructure/adapters/src/persistence/postgres/workflows/claim.rs)
of later occurrences of that Script by exactly one. This requires the
matching workflow child ID, actor and Script. An edit or unrelated run
breaks the sequence and the next claim fails. The definition and already
claimed steps remain unchanged.

Backup enqueue and Stack Apply write the exact child identifier into
`workflowruns` in their respective claim transactions. A stale workflow
version cannot overwrite a concurrent cancellation or child admission.
Cancellation
is idempotent and skips future actions. If execution permissions change,
Core still waits for an accepted native claim to settle before releasing
the Stack. The native workers own recovery. The workflow rechecks backup
availability, one-to-one mount coverage, the saved snapshot IDs and
execution permissions before Apply. Stack completion records
only the container IDs observed for that Apply. The workflow waits for the
committed receipt and fresh, complete health evidence for its release and
containers. A reported Docker probe time must postdate the receipt.

The Stack version used for health verification starts at the committed
Apply version. [Saving an image check](../../src/infrastructure/adapters/src/persistence/postgres/stacks/update_checks.rs)
can advance it by one in the same transaction, including during the
automatic post-Apply refresh. This requires the active run's successful
receipt, the same release and an exact match on the previous version.
An edit or another Apply breaks that sequence. Advancing the run revision
prevents a worker that read across the refresh from recording a false
failure. The refresh also wakes the worker to retry promptly. The original
request version and captured container IDs stay fixed.

The [first save of verified health](../../src/infrastructure/adapters/src/persistence/postgres/workflows/runs.rs)
locks the Stack and rechecks the idle state, release, version and successful
receipt for this run. An intervening claim or edit makes the worker reread
the evidence before it can advance. Once recorded, the health result
belongs to that step and later actions can finish independently.

Missing backup evidence or an unconfirmed receipt stops the run. The terminal
write also records pending evaluation when that outcome has a selected
rule. It releases the Stack independently of alert creation. The workflow
worker reconciles pending evaluations using the same lease and due queue.
See [workflow alert evaluation](monitoring-and-alerting.md#workflow-outcomes).

Runs upgraded from direct channels during Backup, Deploy or Health
retain their native child claims. Migration 0017 records
`SkippedOnUpgrade` independently of the run outcome. Later transitions
preserve that notice. Core cannot infer an authorized rule from a
channel ID. It never replays an ambiguous direct send.

## Regression coverage

- [Deployment service tests](../../src/features/deployments/src/service/tests.rs) cover disconnected callers, rejected admission, preflight failure, completion retries and stale claims.
- [Backup admission](../../src/infrastructure/adapters/tests/backup_execution/admission.rs) and [completion tests](../../src/infrastructure/adapters/tests/backup_execution/completion.rs) exercise contention, recovery and failed result writes.
- [Workflow admission and recovery](../../src/infrastructure/adapters/tests/stack_persistence/workflows.rs) exercises request replay, atomic child correlation, expired snapshots, cancellation and image checks before and after intervening Stack changes. [Health evidence tests](../../src/features/workflows/src/service/evidence.rs) reject stale, mismatched and partial observations.
