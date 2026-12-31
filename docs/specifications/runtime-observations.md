# Runtime observations and reconciliation

Docker events accelerate inventory updates. A collector also needs a way to
recover after a missed event, a replaced Agent session or an incomplete read.
Core maintains the durable projection that authorized readers see.

## Platform maintenance

Administrators can set availability at registration or update it later. Registration
still validates Local and Direct connections and supports pending Edge enrollment.
The initial status and deadline are saved in the registration transaction. The Platform
row owns the manual enable flag, optional UTC resume deadline, reason, recurring
windows and next wakeup. A manual pause overrides windows. At expiry, evaluate
the windows at the current instant, including after downtime. The existing
scheduler runs PlatformAvailability as a persisted deadline. Windows use the
alert quiet-hours parser with minute precision and an exclusive end for maintenance.
Overnight weekly windows start on the selected weekday. Adjacent maintenance
windows form one uninterrupted pause. Alert quiet hours retain inclusive ends.

Write the effective status, settings, deadline, activity and wakeups in one
transaction. Disabled and Maintenance exclude the Platform from monitoring and
block new runtime access. Late observations must respect the Platform row lock.
Return Unknown for attached workload status without changing persisted workload
or operation state. Resume through Offline and normal discovery. Edge identity
and session handling remain independent of maintenance. Edge observation workers
follow the same target registry as Direct and Local workers. Removing a target
stops inventory and statistics for the Platform and its Swarm nodes. Resume
reuses any connected sessions. Batch writers recheck availability under the
Platform lock before accepting samples or updating metadata.

Calendar jobs stay registered during a pause. The schedule catalog and upcoming
runs exclude paused work from the next-run calculation. The catalog reports a
`paused` flag independently of the displayed reason. Script and backup
admission lock the relevant Platforms and defer while a transition is due.
This keeps a job scheduled for the start of maintenance from running ahead
of the transition worker. PlatformUnreachable evaluation
locks the Platform row against a concurrent pause. A queued notification claimed
during a pause is discarded without removing the incident.

Regression coverage includes the Platform availability and quiet-hours unit
tests and the PostgreSQL-backed platform_creation_http, resource_schedules and
alert_persistence suites.

## Decide how much to read

The [event policy](../../src/features/platforms/src/jobs/event_policy.rs)
selects the smallest useful follow-up for the target.

| Observation | Response |
| --- | --- |
| Known container starts, pauses or exits | Apply a [lifecycle delta](../../src/features/platforms/src/jobs/container_delta.rs) with the Docker ID and observation time. Avoid fetching unrelated metadata. |
| Resource delta cannot be applied | Reconcile the corresponding container, image, volume or network scope. |
| Swarm membership may have changed | Mark the Swarm view for refresh. A committed health-only change does not require a cluster inventory scan. |
| Host package state changes | Request a host update refresh independently of Docker inventory. |
| Unknown event | Avoid a global scan. The subscription handles actual stream loss through reconciliation. |

A successful connectivity probe establishes reachability. It cannot certify
the completeness or freshness of every inventory. Reconnect and periodic
reconciliation repair gaps. Bound work per Platform and, where applicable, Node.

## Prevent a late read from undoing a write

Consider a container inventory read that begins before a Deployment replaces
its container. The old snapshot may finish after the replacement is visible.

1. Capture the [collection generation](../../src/features/platforms/src/jobs/generation.rs)
   for the Platform, optional Node and resource kind. This in-process marker
   coordinates overlapping reads and writes. PostgreSQL owns retained state.
2. Check the relevant generation, timestamps, resource revision and
   [Agent session](agents.md) before accepting the observation. Do not mix
   node-local identities with the manager's observations.
3. Preserve command ownership in the [inventory write](../../src/infrastructure/adapters/src/persistence/postgres/platforms/inventory/).
   Only a complete snapshot of the relevant scope can infer removal from
   absence. A targeted removal event must match the affected identity.
4. Advance freshness for accepted observations even if no semantic field
   changed. Publish affected changes after commitment. An observation can
   update a workload projection without completing a pending operation.

[Inventory persistence tests](../../src/infrastructure/adapters/tests/platform_inventory_persistence.rs)
cover locked parents, replaced containers, adoption and store recreation.
[Inspection tests](../../src/infrastructure/adapters/tests/container_inspection.rs)
and [daemon event fixtures](../../src/infrastructure/adapters/tests/daemon_event_compatibility.rs)
cover the adapter boundary. See [monitoring](monitoring-and-alerting.md)
for historical samples and [realtime](realtime.md) for delivery to the UI.
