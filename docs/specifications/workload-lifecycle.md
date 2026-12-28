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

## Stack command ownership

Core admits state changes, deletion and manual drift repair through the
[Stack task owner](../../src/features/stacks/src/service/control.rs) before
work begins. Dropping the HTTP response cannot abandon an in-flight command.
Publish Apply, state and deletion claims after the transaction commits.
Publish the resulting change after settlement or release, including a
rejected batch preflight. An unconfirmed claim remains subject to recovery.
See the [disconnect tests](../../src/server/tests/stacks_http/task_ownership.rs).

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

## Stack releases

When saving settings, persist both sides of **Stack Updated** in the same
transaction. Host activity snapshots include the registry ID, update behavior,
destroy-before-deploy setting and configured build image bindings. Exclude
Host paths, file text, hook commands and runtime observations. Compare recorded
settings without actor differences. If a Host event has no recorded difference,
explain the missing detail without inferring past settings from the current Stack.

List the current version first when a successful full Apply established its
snapshot. Read its deployed settings from the applied snapshot, since the
editable release row can already contain a draft. Show one row per version.
Only earlier healthy versions are rollback targets. Reject the current version
even when a saved edit has created a separate snapshot with another ID.
See the [Stack release tests](../../src/server/tests/stacks_http/releases.rs).

**Preview Config** puts the selected release on the right. Compare the current
release to its previous healthy version and older releases to the current
deployment. When the current attempt has no deployed snapshot, compare with the
newest other healthy release without marking it as current. Use a read-only
snapshot when there is no comparison release. Show whitespace changes in file
diffs, including YAML indentation. Preserve array order and embedded text,
sort mapping keys and exclude live Host observations and drafts. Include the
resolved Git commit when available.

Host comparisons resolve both release IDs against the same Stack history and
platform. Open only stored Compose, project environment, service environment
and label inputs. Require release and private Host file permissions. Return one
file's text per request with no-store caching and audit its path. Never read
live disk or disclose mounted files through release history. Exercise these
boundaries in the [Host HTTP tests](../../src/server/tests/stacks_http/host.rs).

## Compose import status

Initialize the Stack status from the locked container rows used to verify
the import. Use the same state rules as inventory reconciliation. A complete
inventory sweep also reconciles imports still marked Created while preserving
unattached drafts. On a Swarm manager, imported Compose containers remain
the source of status until conversion to native services.

The Stack view exposes `hasApplied` from the saved full Apply baseline.
Import and inventory alone cannot establish that baseline, create a rollback
target, or enable scheduled image or Git checks. Drift checks and repairs
require that baseline for scheduled scans, Docker events and direct requests.
Keep Docker health check coverage separate from the lifecycle status.

## Host files

Show **Browse projects** only when the selected executor reports configured
roots. Scan directories on request. Selecting a result previews that selection
through the same checks as **Load Compose file**. Typing a path or restoring an
Add Stack draft must not trigger a file read.

When Add Stack detects an unmanaged Compose project, **Import Stack** validates
the current Host selection and opens the standard import confirmation in place.
Keep the loaded revision and form settings through cancellation. Validate again
on retry and submit the returned fingerprint with the same selection. A blocked
import must never fall back to Create.

[Host selections](../decisions/0015-host-stack-source.md) belong to Linux
Standalone Stacks. Confirm against a fresh executor read and current inventory.
The import transaction associates the reviewed IDs without starting Docker
operations. Inventory restores only exact container IDs on the same Platform,
daemon and Compose project. Reviewed IDs can be unlabelled or retain the
verified former owner's labels after that Stack was detached. IDs from the
last deployment require the current Stack's labels. Exclude system and Swarm
containers and reject conflicting ownership labels.

Expose unresolved membership as `needsContainerReview` on Stack detail
snapshots, separately from file errors. Show **Review containers** to
administrators in the warning only. If new dependencies block the review,
let the administrator explicitly preview their names for the saved selection.
Revalidate both the live files and membership on confirmation. This step
does not approve new inputs for deployment.

Use the shared single and bulk Delete path for every Stack source. Recover
interrupted claims for Host files too. Verify ownership before removing
Docker resources. Preserve named and anonymous volumes on Local, Direct and
Edge connectors. Offline deletion leaves Docker untouched.

**Stop managing** requires Stack Delete permission, the current row version
and the exact Stack name (Compose project name for Host files). Reject busy
Stacks. Remove the record and release ownership in one transaction without
calling Docker. Publish the deletion only after commit.

Serialize competing Host reservations by daemon and project, including
imports and Apply from another Platform using Git or Web Editor. Keep the
link snapshot until the first successful full Apply. If that deployment
used different files, discard the undeployed snapshot in the same transaction.

Use the same private working directory layout for preview and Apply, including
empty directories. Compose interprets the selected project environment.
Generated bindings must stay separate from selected inputs, including absent
optional files. An environment file also used as a live config is captured
once and remains read-only. See the [executor regressions](../../src/infrastructure/docker/src/stacks/host/tests.rs).

Apply the normal workload storage checks to translated bind sources. Private
Stack errors can report the fixed administrator requirement and the ban on
binds under `/home` without quoting rendered paths or Compose output.

The leased Stack monitor checks selected files even before the first deployment
and with drift disabled. Alongside the five-minute background pass, authorized
Stack detail subscriptions share a check every ten seconds per open Host Stack.
Rotate through up to 12 Stacks per tick with four concurrent reads. Release
interest on unsubscribe or disconnect. Publish Stack invalidations after
recording the observation, including a new revision of the same pending files.
Reading a tab only sends an invalidation when the stored observation changes.
Compare against the initial snapshot until a successful
full Apply. Use the applied services for runtime drift and the applied inputs
for image checks. Recheck the target, file revision and membership before
automatic execution. A successful rollback uses the selected release and
leaves newer disk edits pending. See the [operator guide](../content/docs/resources/stacks/host-files.md)
and [HTTP regression](../../src/server/tests/stacks_http/host.rs).
