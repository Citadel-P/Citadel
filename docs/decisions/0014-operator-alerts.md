# 0014 · Give Operators the same owner-based event visibility as Viewers

**Status** · Accepted

## Context

An Operator could manage a workload yet miss an alert visible to a Viewer of
that workload. Granting global Alert Read would expose unrelated events and
rule configuration.

## Decision

Extend [0013](0013-viewer-alerts.md) to the built-in Operator role. Use the
same current owner check for both roles, including enabled team membership.
Keep rule, delivery, acknowledgement and resolution grants separate.

## Consequences

Operators can investigate events for resources they can read. Removing a
resource or revoking access can remove that history from view. Existing
explicit Alert grants still apply independently.

## Evidence

See the [shared scope](../../src/infrastructure/adapters/src/persistence/postgres/alerts/viewer.sql)
and [HTTP tests](../../src/server/tests/execution_resources_http/update_alerts.rs).
