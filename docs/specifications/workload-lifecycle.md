# Workload lifecycle

A saved configuration describes the next desired deployment. A successful
operation records what Citadel applied. Docker observations describe what is
running now. Those three states can diverge without a data inconsistency.

## Host source boundary

[Host links](../content/docs/resources/stacks/host.md) are files-only. Discovery
and capture run on the native Local executor through a bounded reader. Core
compares two descriptor-relative captures, including optional absence, and
checks the live project is empty before linking. A review is bound to the
actor, credential, Platform, daemon, policy revision, mapping, tree and inputs.
The short-lived review stores an encrypted digest of that evidence. PostgreSQL
consumes it while creating the Stack, protected baseline and reservation.
Key rotation and recovery verification cover both protected fields. File and Docker observations cannot form a transaction with
PostgreSQL. An outside writer can still create an object after the check.
The link grants no access to that object.

The Created revision contains the descriptor. It is not a successful release.
The generic Stack view omits Host selectors and the Activity omits the source
snapshot. The Stack view computes review and removal capabilities using grants
on the linked Platform. Recheck authorization before returning comparison
results or source diagnostics. Stop managing
is a versioned database transaction and cannot dispatch Docker operations.
Generic Delete, Apply, rollback, state changes, copying and managed file access
are denied. Project authorization, Automatic admission, save, Agent transport
and running-project import remain disabled. The ownership and outcome rules
in the Stack feature do not establish end-to-end Docker parity.

The Local Docker transport verifies the sender of a Unix socket ping response
with Linux `SCM_CREDENTIALS` before and after the read. The socket identity,
serving process, installed `dockerd` executable and shared mount namespace
must verify even when systemd opened the listener. The router also rechecks
daemon ID, data root and Standalone mode before returning either a successful
read or a source diagnostic. Authorized discovery errors reach the Add Stack
form.

The mapping pins root identity and access plus the project's sorted data
reservations, including unused paths. Each read enforces the active policy.
When the exact original ordered whole-root fingerprint still verifies, a
manual comparison can reseal the original baseline with the project-scoped
fingerprint in the same transaction. No comparison adopts edited files or
changed permissions.

The leased Stack monitor checks the working directory even when no dependency
uses it. It parses the approved Compose files before reading dependencies. It
compares only dependencies present in both graphs with the same role and path,
using current requiredness. Removed or new references count as changes. A
generation and observation sequence fence late results, including a manual
comparison that finishes after a newer one.
A successful manual comparison supersedes a pending scan.
Only a state transition invalidates the Stack view. Check times leave its
edit version alone. Offline targets back off without reading source files.

The Local reader reserves exact data paths independently from input access.
A private mount projection goes through the system Compose parser. The reader
compares declared and merged mounts, preserves creation settings and checks
parent and object identity without reading application data. An omitted
working directory uses the first Compose parent. Only the working directory
accepts a literal `.` to select the project root. Manual comparisons key
effective binds by service and container destination. An empty bind block
enables creation in the verified Compose model. A missing block remains
distinct. Object and parent identities are compared separately by effective
host path, so a change of destination cannot hide a replacement. Comparison
results omit the host paths. This supports source review only. Deployment
with binds requires separate verification of native execution, live mounts
and container continuity.

Regression coverage includes the Stack feature's Host tests, the adapter
filesystem tests, `stack_persistence`, `stacks_http`, `encryption_rotation`,
`platform_inventory_persistence` and the [isolated Local runner](../../test/scripts/test-host-stack-source.sh).

## Choose the owner before acting

| Managed resource | Runtime identity and lifecycle |
| --- | --- |
| [Deployment](../../src/features/deployments/src/service/apply.rs) | One Standalone container on the selected Platform. Recreate can replace its Docker ID. Preserve an intentional stop when preparing a replacement. |
| [Standalone Stack](../../src/features/stacks/src/service/apply.rs) | A Compose project. Use the applied project identity and service membership when reconciling containers. |
| [Swarm Stack](../content/docs/resources/stacks/swarm.md) | A group of Services in a Stack namespace. Swarm manages Task placement and convergence. |
| [Managed Swarm Service](../../src/features/swarm-services/src/service/apply.rs) | A Service managed independently of a Stack. Operate on the Service through its manager. Tasks may move or disappear. |

A Task container cannot be adopted as a standalone Deployment. For an
existing Compose project or Docker Stack, import the whole project or
namespace. [Adoption](../content/docs/guides/adopting-existing-workloads.md)
records the reviewed configuration and association. It leaves the running
workload untouched. Some update checks need the deployed image digest or
Git commit recorded by a later Citadel deployment. Restarting a container
in Docker cannot supply that evidence. A later apply can replace resources.
Preserve the original source until the configuration has been verified.

Duplication starts from configuration. Treat copying storage as a separate
[resource copy](../../src/features/resource-copies/src/service.rs) with its
own target validation, permissions and [restore rules](backups.md).

## Interpreting an apply

1. Claim the target revision. Resolve inputs, including the selected image or
   [Git revision](gitops-and-automation.md), [secret references](secret-bindings.md)
   and file mappings. A failure at this stage can leave the old runtime intact.
2. Execute against the claimed target. A failed operation after mutation may
   leave partial changes. Use [operation recovery](durable-operations.md)
   when the external outcome is uncertain.
3. Reconcile [runtime observations](runtime-observations.md) for the current
   resource identity. A late removal for a previous container must not erase
   a replacement's state.
4. Evaluate health using the applied topology. Pending edits cannot change
   expected membership. A successful apply cannot override an unhealthy probe.
   A stopped container alone does not prove requested inactivity. For a
   replicated Service, an applied scale of zero is intentional inactivity.

See [the health decision](../decisions/0008-workload-health.md).
For regression cases compare [Deployment recovery](../../src/features/deployments/src/service/tests.rs),
[Stack topology](../../src/features/stacks/src/health.rs),
[Service scaling](../../src/features/swarm-services/src/health.rs) and
[workload summaries](../../src/frontend/src/pages/workload-summary.test.tsx).
