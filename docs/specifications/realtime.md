# Realtime synchronization

A resource page must converge on the latest state the viewer can read, including
when the viewer navigates away and back during an update. A successful empty
collection, a pending read and a failed subscription are distinct states.

## Choose the owner of the data

| Example | Baseline and subsequent updates |
| --- | --- |
| [Deployments list](../../src/frontend/src/features/deployments/hooks/useDeploymentsGroup.ts) | The authorized list query supplies rows and capabilities. The scoped group can deliver a collection snapshot and named row events. |
| [Global Bindings](../../src/server/src/realtime_groups/reader/application.rs) | Joining and relevant changes signal `GlobalBindingsChanged`. The client reads authorized content over HTTP. The signal carries no secret values. |
| [Operations](../../src/frontend/src/layout/operations/observer.tsx) | For a saved pull, Deployment, Stack deploy or rollback, `operation:<receipt-id>` sends `OperationReceiptUpdated` on join and matching target changes. Core reads the receipt for the initiating actor with current resource access. The target event alone cannot confirm the outcome. |
| [Workflow runs](../../src/frontend/src/features/workflows/hooks/useWorkflowRunsGroup.ts) | Committed steps, cancellations and alert evaluation publish the actor and run IDs internally. For the initiating actor's `workflow-runs` group, read the single run with the same target authorization as HTTP. `WorkflowRunUpdated` carries the resulting public view. Merge it into the recent 100 runs (active first), the matching workflow page, exact lookup and active Stack caches after pending reads. Update the matching catalog result by start time and run ID. Ignore late running snapshots for settled results. A missing or inaccessible row emits only `WorkflowRunsChanged("WorkflowRun")` to reconcile membership without disclosing an ID. Reset cached run pages and catalogs with embedded run results or pending reads. Definition edits invalidate the owner's definitions. Edits and committed run outcomes refresh activity only for the matching workflow and owner. Progress and alert evaluation do not refresh activity. A null hint on join or reconnect refreshes active lists and definition details. Tag catalog changes invalidate both filtered and unfiltered definition reads, including details. See [subscriber isolation](../../src/server/tests/platforms_http/realtime_groups/workflow_changes.rs) and [cache tests](../../src/frontend/src/features/workflows/workflows.test.tsx). |
| [Workflow step output](../../src/frontend/src/features/workflows/steps.tsx) | Only the selected step in Execution follows its native output. Stack and Deployment steps use operation logs. For `script-output:<script-id>:<run-id>` and `backup-output:<run-id>`, Core coalesces output every 250 ms. Shared invalidations carry a cursor without log text. Authorized `RunOutputUpdated` frames identify the native run and kind. `sequence` is the exclusive UTF-8 byte offset within `stream`. A null `after` replaces the retained tail on join, reconnect, eviction or cursor expiry. Otherwise append bytes beyond that cursor, discarding overlap and stale sequences. A gap clears the preview and rejoins only the affected group. Core retains at most 128 previews of 16 KiB each for five idle minutes. Progress receiver loss adds a visible gap marker. The browser caps its own tail at 16 KiB, marks truncation and clears on disconnect, tab change or reselection. Saved native logs supersede live output when the step settles. Output never determines step status. |
| Operation history | The `operation-history` group signals `OperationHistoryChanged` on join and relevant owner changes. The signal has no row data. Reconcile active filtered pages through the authorized HTTP list. Log batches and container metrics do not invalidate the list. |
| Operation output | While a saved detail is open, `operation-logs:<receipt-id>` sends `OperationLogsUpdated` with the latest authorized log page. A committed batch publishes only the receipt ID internally. The viewer merges overlapping sequences, ignores older snapshots and fetches the retained history if a reconnect skips a page. |
| Container statistics | Live observations update the chart. Retained history comes from the statistics store. Gaps in telemetry do not establish an operation or alert outcome. |

For persisted resources, commit the change before publishing a scoped
notification. The [group reader](../../src/server/src/realtime_groups/reader/)
builds the viewer's projection. A shared event must never grant the recipient
access to another actor's data. An invalidation can prompt a read even when no
row payload is safe to broadcast.

## Stack operations

The catalog, Stack details and Services subscribe independently. After a
mutation, reconcile only the affected reads whose group is unavailable.
Keep command results, policy findings and deployment progress on the original
request. On reconnect, rebuild current state from authorized snapshots.

- **Stop managing** pauses reads and realtime subscriptions for the open
  Stack just like Delete. Keep them paused through navigation on success.
  If removal fails, resume them with the current tab and draft intact.
- `StackInfoUpdated` can carry a third argument. The `drift` and `hostFiles`
  hints refresh the corresponding authorized read even at the same row
  version. The `bindings` hint also covers joining again. A routine health
  update should not reread private files or run Compose. Cancel a pending
  first read when a newer snapshot supersedes configuration or drift.
- `ReceiveStackContainersInfo` carries the complete authorized container
  list and its Stack ID. An empty list clears that Stack. Compact
  `ReceiveStackContainerStats` patches update known members only. A host
  file change alone does not require a container snapshot. Preserve only
  unconfirmed lifecycle fields across snapshots. A successful fallback
  read replaces disconnected state, and an access denial hides cached
  containers. Show read failures separately from empty inventories.

## Viewer and Operator alerts and package checks

The [alert snapshot](../../src/server/src/realtime_groups/reader/application.rs)
contains the latest 100 authorized events. The second argument to
`AlertEventsUpdated` indicates an owner deletion or archive. In that case the
[alert feed](../../src/frontend/src/features/alerters/alert-events/hooks/useAlertEventsGroup.ts)
discards cached pages and rechecks open details outside the window. An older
event entering the window after a deletion does not trigger a new notification.
An access denial hides any earlier detail, including a cached live copy.
For the same authorized event, an acknowledgement takes precedence over
an active status and a resolution takes precedence over both. Apply this
ordering to the bell, cached list rows and open details when HTTP reads
and realtime snapshots arrive out of order. An older status must never
restore an action or hide the resolution note.

Merge new notifications into the first untagged page in descending creation
time and event ID order. A refreshed page already counts notifications that
have moved past its last row. Refresh later pages from the server when the
live window changes so each page keeps its own rows and total.

On reconnect, cancel pending first reads of the profile, alerts, host package
details and Swarm node coverage before refreshing them. A complete authorized
`PlatformUpdated` snapshot supersedes an older pending Platform read. See the
[reconnect tests](../../src/frontend/src/lib/context/realtime-provider.test.tsx)
and [alert feed tests](../../src/frontend/src/features/alerters/alert-events/hooks/useAlertEventsGroup.test.tsx).

For Needs attention, refresh relevant scopes on backup coverage, policy,
repository, entitlement and node coverage changes. The next timed snapshot
also accounts for future schedule deadlines, current workload checks, host
checks and node heartbeats across the authorized scope. Keep this deadline
separate from the public security assessment expiry. A clean check can
expire and add a Coverage row when the assessment is already incomplete.

## A list read races with an update

Consider a Deployment list containing A and B. While the browser opens the
page, B changes. Showing B alone would silently hide A. Installing the old HTTP
response last could undo the change to B.

1. Derive the query arguments and group name from the same
   [collection scope](../../src/frontend/src/hooks/useCollectionScope.ts).
   Wait for stored filters to be ready. Changing a membership filter starts
   a new scope, even when the user later returns to a previous filter.
   The `catalog` flag changes the HTTP projection only. It does not select
   a different realtime group.
2. [Read the collection](../../src/frontend/src/hooks/useQueryReconciliation.ts).
   The synchronous `currentRead()` lookup reads the React Query cache and any
   in-flight promise. It issues no network request. This covers the interval
   between cache publication and React notifying the component.
3. [Subscribe](../../src/frontend/src/hooks/useCollectionSubscription.ts) and
   [reconcile rows](../../src/frontend/src/hooks/useCollectionRows.ts) by ID.
   Preserve overlapping changes and deletion markers when applying a baseline.
   Ignore callbacks from a released scope. An authoritative live collection
   snapshot takes precedence over a late HTTP baseline.
4. Preserve omitted fields in partial updates where the resource requires it.
   A capabilities-only cache write must not consume pending row changes.
   A failed read cannot establish that the collection is empty.

## Losing synchronization

- **Connection or group unavailable.** Core advertises realtime capability.
  Check current group membership when a mutation settles. The shared query
  reconciliation path cancels stale reads and invalidates affected queries
  without an active subscription. A connected socket alone is insufficient.
- **Slow consumer.** A lagged broadcast receiver forces resynchronization.
  An oversized group snapshot can instead produce a group capacity error.
  [Group handling](../../src/server/src/realtime/groups.rs) distinguishes the two.
  On reconnect, rejoin and reconcile instead of assuming uninterrupted delivery.
- **Access changes.** [Subscription authorization](../../src/server/src/realtime/subscription.rs)
  watches the actor's authorization generation. Revocation can close a
  connection without another resource event. New reads and joins must pass
  [current authorization](authorization-and-licensing.md).

## Regression coverage

Exercise [row reconciliation](../../src/frontend/src/hooks/useCollectionRows.test.ts)
and [resource navigation](../../src/frontend/src/lib/context/realtime-resources.test.tsx)
with overlapping reads, updates, deletes and retries. The
[server subscription suite](../../src/server/tests/realtime_subscription.rs)
covers reconnects, capacity, lag, revoked actors and invalidations.
