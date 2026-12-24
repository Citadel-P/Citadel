# Workload lifecycle

A saved configuration describes the next desired deployment. A successful
operation records what Citadel applied. Docker observations describe what is
running now. Those three states can diverge without a data inconsistency.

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
