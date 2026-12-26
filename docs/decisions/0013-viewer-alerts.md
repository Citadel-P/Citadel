# 0013 · Show Viewers alert events for readable resources

**Status** · Accepted. [0014](0014-operator-alerts.md) extends this decision to Operators.

## Context

A Viewer can inspect host updates on a Platform. Without event visibility the
same user could miss a security warning in the dashboard and bell. A global
Alert Read grant would also expose rule configuration and unrelated history.

## Decision

Give the built-in Viewer role a read path through each event's current resource
owner. Use the same actor and team scope as the resource catalog. Preserve
explicit Alert permissions and administrator-only update notices. Keep
acknowledgement, resolution, rules and delivery permissions separate.

## Consequences

The event history available through Viewer changes as owners disappear or
access changes. Operators with independent alert grants can still review
historical incidents. The dashboard can also surface a current host security
finding when nobody has configured an alert for it.

## Evidence

See the [authorization specification](../specifications/authorization-and-licensing.md#viewer-and-operator-alert-visibility),
[alert queries](../../src/infrastructure/adapters/src/persistence/postgres/alerts/events.rs)
and [HTTP tests](../../src/server/tests/execution_resources_http/update_alerts.rs).
