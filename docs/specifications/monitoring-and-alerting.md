# Monitoring and alerting

A live reading, a plotted average and an alert evaluation answer different
questions. A short spike may be visible in one and absent from another.
Changing a chart range or display mode must not change rule evaluation.

## From samples to history

- [Telemetry workers](../../src/server/src/workers/statistics/) separate
  ingestion from bounded, batched writes. Retries and discarded telemetry are
  accounted for. Operation state and durable alert observations must survive
  independently of the telemetry queue.
- Keep source identity when combining samples. Compute network and block I/O
  changes per source before aggregating. A reset or a new container needs
  its own baseline. A missing counter cannot establish zero I/O.
- [History storage](../../src/infrastructure/adapters/src/persistence/postgres/platforms/statistics/)
  combines recent raw data and sealed summaries. Preserve weights, missing
  values and counter resets. Keep data needed by pending alert observations.
  Use coarser summaries only for compatible complete intervals.
- Current values can be newer than a chart bucket. Missing containers can make
  Platform totals incomplete. Leave gaps where history is unavailable.
  The [monitoring guide](../content/docs/operations/platform-monitoring.md)
  defines display intervals, retention and available views.

## Notification presentation

[Notification titles](../../src/features/alerts/src/events/notification.rs)
combine severity, a bounded single-line resource name and the alert condition.
The [Discord sender](../../src/infrastructure/adapters/src/external/alerts/shoutrrr.rs)
sets `splitLines=false` on the outgoing Shoutrrr URL. This keeps short
multiline messages in one embed while preserving stored channel settings
and the sender's size limits. Other transports keep their original URLs.

## Workflow outcomes

Each manual or automated run pins one optional rule ID per terminal outcome. Saved workflows use the name from the run snapshot and evaluate the final outcome once, after all steps finish or execution stops. The
initiator needs Execute on each selected rule at admission and on the
applicable rule at evaluation. For a Stack backup the Stack and policy
permissions remain required, and the Stack owns visibility, scope and
cooldown. Other workflows accept only unscoped Workflow rules. Core
rechecks the actor's action grants. A single independent target owns
visibility and cooldown even when used repeatedly. Runs with multiple
independent targets use the Workflow as the owner. For access through the
owner, a viewer must own the historical run and retain access to every
referenced resource. Administrator and explicit Alert grants still apply.
The run ID identifies
the incident. Channel links open the shared alert and its resource link
opens the target. The alert sheet offers a run link
only when the actor's exact run query returns that event's ID. Deleting
a custom rule cascades to its events and clears the run's event ID while
preserving the recorded creation result.

The [outcome summary](../../src/features/workflows/src/notification.rs)
uses the recorded step and child evidence. Duration spans the recorded
start and finish times, so delayed evaluation and delivery retries do not
inflate it. [Channel presentation](../../src/server/src/alert_delivery/linked.rs)
adds a Discord **View alert** link or a plain URL to the outgoing copy.
Older queued events without summary fields retain their original message.

Rule list and detail responses expose the same `isSystem` classification
as rule configuration. The selector uses it with the current Advanced
Alerting entitlement. Changing Stack preserves selections. An unavailable
selection blocks submission until replaced or explicitly cleared, including
when the Alerts section is collapsed. Core revalidates at admission.

[Workflow evaluation](../../src/infrastructure/adapters/src/persistence/postgres/alerts/workflows.rs)
locks the terminal pending run and selected rule. It passes only that rule
to normal selection, preserving Advanced Alerting enforcement, scope, quiet
hours and cooldown. No fallback rule can receive the event. The event, any
automatic Info resolution, delivery outbox entries and run result commit
together. A retry sees the recorded result. External delivery uses normal
per-channel retries and cannot change the run outcome. The
[PostgreSQL regression tests](../../src/infrastructure/adapters/tests/stack_persistence/workflows.rs)
exercise explicit selection, replay, permissions, suppression and fan-out.

## Why an alert might stay quiet

| Signal | Evaluation |
| --- | --- |
| CPU, RAM or disk threshold | Count consecutive qualifying evaluations. CPU and RAM use smoothed samples. A below-threshold result resets the count. Chart points are not evaluations. |
| Multiple matching rules | Select the highest-severity match for the type and resource. Waiting for its required count or cooldown does not promote a lower-severity rule. |
| Existing incident | An open incident prevents duplicates. Cooldown limits new events and does not schedule reminders. |
| Host security packages | A fresh positive security count matches. A fresh zero clears the condition. A stale or unknown count produces no security observation, even if ordinary updates are available. |
| Stale package checks | The timer starts with a recorded successful check. The result becomes stale twelve hours after the earlier of the query and metadata refresh. A host with no recorded check has no deadline. |

The [dashboard Security filter](../../src/infrastructure/adapters/src/persistence/postgres/dashboards/attention.sql)
uses Platform Read and stored PackageKit reports independently of incident
visibility. Count each matching Platform once and sum positive security counts
across current reports. Ignore unavailable or in-progress results, offline
Platforms, stale projections, and checks whose query or refresh is six hours old.
Use the connector for the manager. A worker also needs a connected, unrevoked
binding with the current protocol, a heartbeat within two minutes and a successful
runtime reconciliation. Include the earliest matching report or heartbeat expiry
in the dashboard subscription deadline. The Security tab uses live node coverage
and shows package and workload counts separately. Display expiry cannot resolve
an incident. [Dashboard tests](../../src/server/tests/dashboards_http/attention.rs)
cover disabled policies, tag scope, expiry, binding changes and Swarm aggregation.

The Security badge and pagination both use `securityTotal`. It counts the
union of owners with confirmed findings (`security`) and owners
with missing, stale or unclassified reports, unreachable nodes and
incomplete or unverified workload checks. Rank confirmed findings first
and show each owner once. Saved Coverage selections open on Security.
An offline Platform in scope represents the outage under Problems.
Disabled workload checks contribute no gaps. A clean workload assessment requires complete
host coverage for Platforms in scope. Include zero-count host reports in
the clean assessment deadline. An unknown count becomes stale when the
report expires. The six-hour display deadline is independent
of the twelve-hour stale-check alert.

The [backup attention read](../../src/infrastructure/adapters/src/persistence/postgres/dashboards/backup_attention.rs)
shares a repeatable-read snapshot with ranking and pagination. Evaluate
enabled idle schedules with the policy cron and time zone after the later
of the policy update and last scheduled run. Allow one minute to start.
Exclude archived policies and repositories and respect service account
entitlements. Overdue schedules and problematic latest completed runs also
count as Problems. Require global policy visibility and complete workload
inventory before reporting unprotected storage. Use the same mount matching
as backup coverage, including separate volume policies. Do not return mount
paths or policy sources through this filter.

Include setup reminders in **All** and their respective tabs. **Security** includes
a missing report on a reachable host with no successful check recorded for
that Platform and node. It still prevents a clean security assessment.
Explicit failures and missing reports after success remain warnings.
**Backups** includes eligible unprotected workloads as reminders until the
instance has a non-archived policy, regardless of tag or resource filters.
Group reasons by resource before counting and paginating **All**. Rank
reminders last so a resource with another issue leads with that issue.

The [host update store](../../src/infrastructure/adapters/src/persistence/postgres/alerts/host_updates.rs)
ignores replays, checks in progress and unavailable results. The
[host evaluator](../../src/features/alerts/src/host_updates.rs) separates
freshness from package classification. Record the observed recovery reason
when the incident resolves. The alert history shows the original trigger,
distinct acknowledgement and resolution timestamps, and the persisted note.
Do not infer installations from a later zero or rewrite historical notes.
[Host alert tests](../../src/infrastructure/adapters/tests/platform_inventory_persistence/host_updates.rs)
cover incident recovery and separate Swarm nodes. Trace [statistics evaluation](../../src/server/src/workers/stats_alerts.rs),
[persisted incidents](../../src/infrastructure/adapters/tests/alert_persistence.rs)
and [delivery settings](../content/docs/resources/alert-rules.md) separately.
Test missing data and counter resets with the [batch persistence suite](../../src/infrastructure/adapters/tests/stats_batch_persistence.rs).

## Container memory

Use the [working set](../content/docs/operations/platform-monitoring.md#container-memory)
for table values, sorting and alerts. It includes active file cache and excludes
inactive file cache. The [chart](../../src/frontend/src/features/docker-resources/containers/container-info/stats/memory-usage.tsx)
defaults to Working set and remembers the viewer's choice of Breakdown.
[Breakdown calculations](../../src/frontend/src/lib/memory-stats.ts) leave
incomplete or inconsistent splits unknown. Even with complete counters,
non-cache memory includes shared memory and kernel charges. A single reading
cannot establish a heap leak.
