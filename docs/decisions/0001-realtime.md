# 0001 · Reconcile HTTP reads and realtime events in shared code

**Status** · Accepted

## Context

Opening a Deployment list can overlap a row update, an HTTP response and a
group join. A component that treats the first event as the entire collection
can lose all unchanged rows. Repeating the GET on every event also introduces
another race with newer changes.

## Decision

Derive the read and subscription from the same scope. Shared hooks reconcile
the current query, authoritative snapshots and row events. Let each resource
define its projection and merge rules. Use invalidation when the client needs
a fresh authorized read, as with Global Bindings.

## Consequences

Collections using the shared hooks inherit fixes for filter changes and late
reads. The hooks must distinguish an empty collection from a pending read
and track which group actually joined. A synchronous cache lookup can be
necessary between a query settling and React rendering the result.

## Evidence

[Realtime specification](../specifications/realtime.md) ·
[Collection state](../../src/frontend/src/hooks/useCollectionRows.ts) ·
[Resource regression tests](../../src/frontend/src/lib/context/realtime-resources.test.tsx)
