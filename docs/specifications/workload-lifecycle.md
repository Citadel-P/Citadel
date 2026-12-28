# Workload lifecycle

A saved configuration describes the next desired deployment. A successful
operation records what Citadel applied. Docker observations describe what is
running now. Those three states can diverge without a data inconsistency.

## Stack creation and import

Web Editor, Git and Host files use the same `CreateStack` command for
Stack metadata and configuration. Validate the Platform, name, description,
tags and source type together. All three sources use the common Compose
project name and registry association. The Host API carries the registry in
the reviewed `images` selection alongside any pinned builds. This association
grants no permission to scan images or run unattended updates.

Create, link and import insert the Stack, tags and initial revision through
the same persistence function. Each operation keeps its own authorization
and transaction, including any project reservations and review consumption.

Apply, rollback and container state actions use the Stack operation semaphore
and Core's task tracker. A dropped response does not release a permit or
cancel settlement. Reject new operations once task admission closes. Release
a managed Apply claim if admission fails after claiming. State actions and
reviewed operations acquire their claims inside the tracked task.

Stack capabilities and the transaction use the same permission requirements.
Evaluate the Stack grants once per authorization check, using a fresh read
for each execution permit. A linked Stack also needs the applicable Platform
source grants. State actions require Execute and verified membership and do
not grant access to project files.

## Host source boundary

The Host Compose decisions explain why projects
[stay on the host](../decisions/0015-host-compose-sources.md), how
[container ownership differs from deployment approval](../decisions/0016-host-compose-ownership.md),
what [confirms a release](../decisions/0017-host-compose-releases.md) and why
[listing directories grants no project access](../decisions/0018-host-compose-access.md).

The Host root list accepts an authenticated human session over direct HTTP
after the usual discovery grants. Return only directory IDs and capabilities.
`canLoadFile` requires a qualifying administrator session with management rights.
Set `requiresSecureConnection` and disable all actions on nonlocal HTTP.
All project reads and actions require TLS, HTTPS verified by the trusted
proxy middleware for that request, or unforwarded local HTTP. The immediate
trusted proxy can be a Docker bridge peer. For a loopback public HTTP URL,
Host requests may use another allowed loopback name when the browser origin
matches the request host and the configured public port. This does not add
a CORS origin or establish that the connection is local.
For a containerized Core using local HTTP, match the loopback
public URL and request port, verify the mounted socket and the running
container ID, and check its current bridge gateway and loopback-only port
bindings. A private peer address alone cannot establish local access.
Keep the configured browser origin checks and Agent TLS policy in force.

An administrator can [load one project](../decisions/0020-host-project-paths.md)
by absolute YAML path. Previews default to metadata. The
[Compose preview decision](../decisions/0021-host-compose-preview.md)
allows an administrator to request the selected YAML during load or
link review. [Individual project inputs](../decisions/0022-host-input-preview.md)
open separately. Check a linked role and path against the protected graph
and the current Compose declarations. Recheck access after execution and
record successful linked views without the path or contents. Keep input
reads separate from YAML saves and deployment snapshots.

Resolve the current Host selection and execution target under the same
link lock. Use the desired selection even after a rollback. Release the
lock before contacting the executor. While a save is unsettled, withhold
document handles and dependency metadata from the file picker. Only the
writer and administrators can retrieve its recovery handle.

For a config preview, check the exact read-only file grant and the Docker
mount inventory, including stopped containers. Every existing attachment
must be a read-only bind of that exact path. A mounted parent, writable
attachment, unknown access mode or secret declaration blocks the preview.
Recheck the inventory before returning text. An unsupported text format
or size only prevents previewing that file. Keep identity failures distinct
so the user must refresh a stale selection.

Stage the verified
directory identity, exact relative mount grants and a digest of the selections
and ordered file identities outside the shared catalog.
Include absent optional inputs. Bind each preview to the actor, session,
credential, Platform and daemon. Image choices are covered by the subsequent
link review. Check the digest before reading the dependencies and again
against the captured inputs. Discard it when consuming the mapping in the same transaction
as the link or import. Only that Stack may use the resulting mapping.
Restore drops unconsumed selections. Unmanage cascades the linked mapping.

The default [Host link](../content/docs/resources/stacks/host.md) starts with files only. Discovery
and capture run through the bounded Docker Host source executor. Core
compares two descriptor-relative captures, including optional absence, and
checks the live project is empty before linking. A review is bound to the
actor, credential, Platform, daemon, policy revision, mapping, tree and inputs.
The review stores an encrypted digest of that evidence. Migration 0006
removes the separate five-minute limit for Link and Import. Pending paths
and these one-use reviews expire with the earlier of the browser session
and the access token used to create them. Subsequent previews remove expired
records. Core checks authorization again and recaptures the project before
PostgreSQL consumes the review and creates the Stack, protected baseline
and reservation in one transaction.
Key rotation and recovery verification cover both protected fields. File and Docker observations cannot form a transaction with
PostgreSQL. An outside writer can still create an object after the check.
The link grants no access to that object.

The Created revision contains the descriptor. It is not a successful release.
The generic Stack view omits Host selectors and the Activity omits the source
snapshot. The Stack view computes review and removal capabilities using grants
on the linked Platform. Recheck authorization before returning comparison
results or source diagnostics. Stop managing
is a versioned database transaction and cannot dispatch Docker operations.
Generic Delete, copying and managed file access are denied. Reviewed Apply,
rollback, guarded state changes, Automatic admission, editing, Agent transport
and live project import require a verified Linux Standalone target and an
approved mapping. Each action requires its own live authorization.
A running project uses the unmanaged Compose import flow. Its exact reviewed
IDs remain suspended until the post-commit scan revalidates the full set.
Manual and Automatic admission also commit replacements suspended. The
executor must reproduce the batch, including each member's settings and
network attachments. Activation fences the link, actor or grant, membership
and evidence revisions and checks inventory again. Untouched authorized
peers keep their existing proofs. An interrupted or failed reservation
cannot gain ownership on reconnect. Project navigation is authorized
separately by daemon and project name and never confers container access.
A files-only link cannot claim a project that appears late.

Automatic admission can accept complete online turnover with a continuous
observation interval and unchanged network and bind identities. An
observed empty interval needs the durable named-volume witness. A lost
interval without a surviving member requires explicit review. Historical
admission checks the sealed post-launch observation for the confirmed
attempt against actual image IDs, settings and storage by service and
replica. Ordinary review reports categories of differences without
exposing private values or resolving providers.

Migration 0005 separates the original descriptor and baseline from the
desired selection, approved monitor graph, deployment attempts and confirmed
snapshots. Reviews for an already linked Stack expire after five minutes
and bind the actor and credential to a purpose. Polling sequences fence
competing observations. Changes in evidence invalidate incompatible reviews.
Membership and deployment grants
have independent revisions. Container projections use `verified_stack_owner`
to recheck live decisions and exclude suspended or held slots.
Before dispatch starts the Core job lease owner invalidates the previous
monitoring interval and schedules fresh inventory. Reconnects do the same
for the affected Platform. Neither event retires attempts or permits.
An incomplete inventory suspends access and invalidates the previous
Automatic sample. A newly interrupted membership check schedules a fresh
scan in three seconds. A continued outage backs off to fifteen minutes.
A temporary overlap suspends the approved ID. A complete later inventory
can clear the overlap when one ID disappears. A different survivor needs
its own proof. A storage hold survives both IDs disappearing. A Stack-wide
state request fails on a partial batch even if the remaining worker is
individually accessible.

State settlement checks the completed count against the number of issued
permits. An unknown outcome blocks further permits and suspends the exact
member whose result is missing in the same transaction. An earlier
verified member keeps its own ownership decision. A delayed completion
cannot settle a blocked attempt.

Host Stack statistics recheck owner identities for each subscriber to a
physical sample. The logs reader checks current ownership as each line
leaves the stream. The browser discards cached and buffered lines on
membership changes and disconnects. Checkpoint restore suspends members,
invalidates reviews and permits, and retains unresolved recovery evidence.
Both system and checkpoint restore retain the original save journal identity
in the attempt's plan ID and rotate the execution fence. A restored save
requires administrator recovery. The journal must match the retained identity,
while resolution uses the new fence and a fresh observation. It cannot
reactivate monitoring or authorize a write.

The editor reads the authorized selection and pending save in one transaction
and rechecks the selection before opening a file. A restored link exposes
recovery without enabling the editor. A late write to a displaced file
can reopen a completed save after revalidation. A stale completion cannot
clear that conflict. A changed mapping or selection requires administrator
review on the same project and tree. Recovery binds both observations to the
current selection and journal. It never follows a retired path. A missing
selected file requires administrator acknowledgement and stays absent.

Selection changes, approved decisions and claims preserve private dependency
paths and file identities in the protected monitor graph. Retaining a denial
invalidates earlier reads and scans in the same transaction. The current
claim uses the updated restrictions even if execution is later refused.
This does not add a dependency to the worker's read set. Rolling back preserves
newer restrictions and waits for live comparison before reporting clean files.
Only a confirmed full operation advances the binding comparison, using the
same winning-row metadata as managed Stack Apply.

Migration 0005 adds one bounded inventory watch per dispatched Host
deployment. It collects observed additions and removals for the daemon
and actual project through settlement. An unexpected ID, unexplained
removal, observation gap or overflow prevents confirmation. The decision
and watch consumption commit together. Persistence retries look up a
committed receipt first, then recheck uncommitted results against a fresh
observation without issuing a second command. A conflicting result keeps
the previous release. Evidence of turnover does not identify its author.

Within one Docker inventory, reuse an image inspection only for services
with the same image reference and requested platform. Collect new evidence
at the next verification. Reuse the initial Compose model when the command
is unchanged. After generating an override or substituting bound values,
render again and verify the exact permitted changes.

After an ambiguous HTTP result, send the Host review action `Status` with
the original `operationId` and `reviewId`. For rollback, also supply the
same `rollbackReleaseId` used for the `Deployment` preview. Core
matches the actor, credential, purpose and protected request. An absent
claim returns 404 without preparing a new review or contacting the executor.
Save and deployment receipts remain available offline under the same
session, permission and linked daemon checks. A receipt lookup cannot
issue an execution target. New work still requires an online Platform.

The packaged executor proves its own container identity and dedicated
projection before evaluating Host data sources. Only this verified mount
is excluded from the protected system mounts for the operation. Separate
system mounts, including mounts of stopped containers, still block access.
Generic container and volume admission never receives this exception.

The durable mapping pins the packaged executor image, daemon data root,
verified host mount, projected paths, access flags and directory identities.
The live check also compares the exact running container, start time, PID,
socket and namespace-local mounts across each operation. Recreating the
same executor interrupts observations and invalidates outstanding reviews.
It must pass a new complete check before restoring access to surviving IDs.
A replacement image requires explicit mapping review.

The isolated acceptance suite exercises recovery by same-mount exchange
and reviewed Compose execution. Never use a Created or merely healthy row
as a Host rollback target. Record the authenticated command outcome, effect
verification and release decision separately. A verified release cannot
grant access to new IDs. Unknown command completion retains the claim fence.
See the [acceptance checklist](../../test/host-compose-acceptance.md) for
limits on the evidence from individual suites.

The Local Docker transport opens a fresh Unix connection and checks Linux
`SCM_CREDENTIALS` on the responses. The versioned `/info` exchanges bracket
inventory on the same connection. The socket identity, serving process,
installed `dockerd` executable and native mount namespace must verify even
when systemd opened the listener. The router also rechecks daemon ID,
data root and Standalone mode before returning either a successful read or
a source diagnostic. Authorized discovery errors reach the Add Stack
form.

Only the executor’s `CITADEL_STACK_HOST_ROOTS` defines shared discovery.
Reject shared IDs that parse as private project approvals. Offer only
folders that pass the same project directory checks as Stack selection.
[Private project paths](../decisions/0020-host-project-paths.md) belong to
one preview or linked Stack. Never pass them to root listing or discovery.
Migration 0005 installs the Host schema, including the expiring project
selection and its Stack-scoped mapping.

Configured source roots are dedicated absolute host directories. An omitted
access mode means read-only. Read-only roots can omit `executorPath`.
The shared Core and Agent reader uses an explicit projected mapping or
the Docker marker to select the verification path. The marker alone grants
no access. After verification, resolve an omitted path under `/host` in
Docker or at the original host path on Linux. Keep explicit mappings and
require them for writable roots. Never retry a failed verification in the
other mode.

Exclude system storage, whole homes, hidden
directories, Docker data and Core storage. Resolve each directory without
symlinks, verify the open descriptor against the covering mount and keep
project operations beneath it on the same filesystem. A packaged executor
must also verify the matching read-only host projection, including the
device and mount root for independently mounted filesystems. The optional
writable bind must match the directory relative to that filesystem.
An effective data bind inside a home directory requires an exact project,
path, kind and access grant on that verified executor. All ordinary workload
admission and protected system storage checks remain in force.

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
parent and object identity without reading application data. Both private
and shared file previews check mount metadata after resolving exact grants.
Review repeats the checks. Distinguish unsafe parent ownership or write
permissions from missing objects without revealing host paths. An omitted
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
