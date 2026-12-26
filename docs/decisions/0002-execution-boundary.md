# 0002 · Keep orchestration in Core and execution at the target

**Status** · Accepted

## Context

A Platform can use a local daemon, a Direct connection or an outbound Edge
connection. Swarm adds resources that exist only on a particular node.
Duplicating scheduling and resource selection at each endpoint would give
the same operation several competing owners.

## Decision

Core owns authorization, scheduling, persisted state and target selection.
Resolve a narrow runtime capability through the router. The runtime adapter
or authenticated Agent executes against the selected daemon. Agents enforce
their own operation and target restrictions and have no database dependency.

## Consequences

Resource services can share behavior across transports. Adding a capability
still requires checking both endpoints and the node allowlist. If the owner
of a node-local volume is unavailable, substituting a manager with a
same-named volume could operate on unrelated data. Preserve the target.

## Evidence

[Agent lifecycle](../specifications/agents.md) ·
[Capability interfaces](../../src/features/platforms/src/runtime_provider.rs) ·
[Runtime routing](../../src/infrastructure/adapters/src/connectors/routing/platforms/provider.rs)
