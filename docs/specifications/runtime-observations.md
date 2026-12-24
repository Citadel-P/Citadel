# Runtime observations and reconciliation

Docker events accelerate inventory updates. A collector also needs a way to
recover after a missed event, a replaced Agent session or an incomplete read.
Core maintains the durable projection that authorized readers see.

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
