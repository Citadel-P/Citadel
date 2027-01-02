# Authorization and licensing

A request can require three independent checks. Core must establish who is
acting, whether that actor can perform the operation on the selected resources,
and whether the installation has any required paid capability. Passing one
check cannot satisfy the others.

## Calculate access for the actual target

- Resolve the authenticated principal and its current status. For scheduled
  Scripts and Backups, check the configured run-as identity. Validating a
  [webhook](../content/docs/guides/webhooks.md) verifies the delivery's
  authentication material. It grants no Citadel permissions to the sender.
- Combine direct and enabled Team grants. Removing one source of access can
  leave another in effect. Resource overrides add access to a specific existing
  object. Creating a resource requires the appropriate type-wide permission.
- Check the required level and any specific permission for each target.
  For example, restoring a backup needs Execute and Restore on the policy
  plus Write on the destination Platform. A reference to a credential or
  [secret](secret-bindings.md) can require additional use rights.
- Keep catalog filtering in authorized queries. Protect direct reads,
  mutations and subscriptions even when a caller already knows the ID.
  A frontend capability flag helps render controls and cannot authorize a call.

See the [permission model](../../src/features/identity/src/permissions.rs),
[resource access validation](../../src/features/identity/src/resource_access.rs)
and [access examples](../content/docs/guides/access-control.md).

## Platform security

Use the same [management permission](../../src/features/identity/src/authentication/service.rs)
for policy edits, manual workload scans and manual host package checks. Allow
administrators or human delegates with Custom access control, Platform Write
and `ManagePlatformSecurity` on the target Platform. Platform Read still
allows viewing saved results subject to workload visibility. Scheduled checks
run independently of these requests. See the [HTTP tests](../../src/server/tests/platforms_http/security.rs).

## Host Stack files

For delegated access, require Platform Read with `ManageHostStackFiles` on
the selected Platform. Combine this with Stack Write, `ResourceBindings` and
`RevealPrivateEnvFiles`. Discovery, loading an unlinked project, creation and
import use global Stack grants. Saving files for an existing Stack can use
overrides on that Stack. Check the Platform and Stack independently, including
when the client supplies both IDs. File access never grants Apply.

The profile's `canCreateHostStack` reports the global Stack checks. The
Platform's `canManageHostStackFiles` reports the Platform grant in list, detail
and realtime responses. The executor separately enforces configured directories
and file access. See the [Platform override tests](../../src/server/tests/platforms_http/resource_capabilities.rs)
and [global grant tests](../../src/features/identity/src/tests.rs).

## Viewer and Operator alert visibility

The [owner-based event decision](../decisions/0014-operator-alerts.md) applies to direct
and enabled Team assignments of either built-in role. Use the current owner kind and ID for the event
list, direct detail, unresolved count, bell snapshots and dashboard. Apply
authorization before tag filters, pagination and aggregation. A repository sync
webhook uses its Git repository owner. A missing owner or an instance-wide event
does not qualify. Existing explicit Alert grants remain additive. Core and Agent
update events still require a human administrator.

[HTTP regression cases](../../src/server/tests/execution_resources_http/update_alerts.rs)
cover event visibility, missing owners, tagged reads, team revocation, protected
updates, rule access and denied writes.

## Revocation while a request is running

A read that began before revocation could otherwise populate the cache with
an old grant after the change commits. The [authorization cache](../../src/infrastructure/adapters/src/persistence/postgres/identity/authorization_cache/)
coordinates both sides of that race. Acquire the mutation fence before
obtaining a database connection. Invalidate affected principals through
the commit path. Readers keep their fence through lookup and publication,
including cached denials. Out-of-band ACL changes need explicit invalidation.

For [realtime access](realtime.md), verify the token, subscribe to changes
for the actor, then check live session and role state. Reject a generation
change during authorization. A later invalidation can close affected streams.
Group commands and periodic rechecks still validate live access.

## Paid capabilities over time

The [offline verifier](../../src/infrastructure/adapters/src/security/licensing/verifier.rs)
checks the signed license against the trusted issuer keys, payload rules,
instance identity and time. The [effective state](../../src/features/licensing/src/state.rs)
uses recognized signed capabilities while the license is valid or in grace.
An edition label alone grants nothing. Inactive license metadata can remain
visible while effective access returns to Community.

| Example | Behavior without the required paid capability |
| --- | --- |
| Scheduled Workflow | Run as the owner with current permissions. Continue to enforce the requirements of each action and executor. Script events require Automated Operations. |
| Scheduled Script | Run as an authorized User on Core or a specific Agent. Automatic placement requires Automated Operations and Service Accounts require Custom access control. |
| Scheduled Citadel updates | Require Automated Operations. |
| Scheduled backup running as a User | Continues when the policy, User and permissions remain eligible. |
| Service Account token or run-as identity | Authentication and new run-as execution are suspended. Saved identities and bindings remain available for administration. |
| Paid webhook automation | A listener can authenticate a request without starting a mutation. Recheck eligibility before dispatching queued work. |
| Existing custom role | Existing grants continue to participate in authorization. Restrict expansion while preserving inspection and removal. |
| Running external build | Allow completion or cancellation. Queued work cannot obtain new paid builder capacity. |

Consult the [edition matrix](../content/docs/overview/licensing.md) for
coverage and the [transition worker](../../src/features/licensing/src/jobs.rs)
for time-based changes. Preserve recovery and cleanup paths across downgrade.

## Regression coverage

The [authorization matrix tests](../../src/infrastructure/adapters/tests/identity_authorization_differential.rs)
check the Rust permission definitions and PostgreSQL authorization against
shared fixtures. Also check [cache invalidation](../../src/infrastructure/adapters/tests/authorization_cache.rs),
[subscription revocation](../../src/server/tests/realtime_subscription.rs)
and [license API behavior](../../src/server/tests/licenses_http.rs).
