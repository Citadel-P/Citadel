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

For a [Deployment with SOPS](secret-bindings.md#reusable-age-identities-for-sops),
a pending file blocks Apply and automatic redeploy. Before replacing a container,
Core decrypts the file, checks for collisions with configured environment names
and verifies the credential revision. Only the Docker environment receives the
literal assignments. The `com.citadel.sops-env` label tells Core and Agents to
hide environment values and probe output on inspection. An orphaned container
with this label cannot reconstruct the encrypted file through adoption.

For an independent Swarm Service, full Apply performs the same file and
credential checks before dispatch and marks both the Service and its task
containers. Core stores the sealed upload in the desired spec. The live Docker
Service spec contains the resolved environment. Scale and Force Update keep
that live task template, including the protection marker, even if an unbound
file is pending. Core and Agents hide raw Docker mutation errors and warnings
for protected templates, retaining the HTTP status and warning indication.
An omitted `spec.sops` preserves the upload on update.
Explicit `null` removes it with binding write permission.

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

## Image update evidence

Manual and scheduled checks compare the applied or verified runtime digest
with the observed tag on each workload target. The selected config digest
decides whether that target changed. Keep the two immutable observations
together even when a pull or a subsequent tag change occurs during the scan.
Other architectures and attestations cannot trigger an update.

For imported Compose projects and interpolated image names, Docker may list
only an image ID after a tag moves. Verify project membership first, then
inspect only containers missing a required reference on that same connection.
Use the original `Config.Image` only when the container and image IDs match
inventory and replicas agree on the reference. An inconclusive check must
preserve the previous observation.

After all mandatory comparisons succeed, one optional pass across the workload
can fill in missing OCI labels and public GitHub release links. It processes up
to two target pairs at a time for at most five seconds. Reserve two seconds
before the check deadline or the oldest cached tag expires, whichever comes
first. Lookups reuse the registry scope and credential
revision. Config reads use the selected digest through the existing
[Agent transport](../agent-protocol.md) or local Docker connector.
Core only queries GitHub for anonymous public checks. Use an exact tag or a
single leading `v` alternative after a 404. Verify a supplied source revision
against the tag commit, including when another record identifies that same
release with a leading `v` or a `.git` repository suffix. Conflicting revisions
for one repository leave the version unknown. Concurrent lookups share
transient failures, and a later check can retry. Never persist release bodies
or raw image metadata.

Store changed targets with the parent observation in the same guarded write.
Dropping display data must leave timestamps, notifications, automatic actions
and Apply inputs unchanged. Reads project the saved data without provider I/O.
The [registry tests](../../src/infrastructure/adapters/src/connectors/registries/)
cover immutable comparison and optional lookups. The workload and dashboard
HTTP suites cover authorized projections and stale or cleared results.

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

## Activity snapshots

Record the previous successfully applied spec in the same transaction that
completes Deployment, Stack and Swarm Service Apply. Recovered Swarm applies
use the same event shape. Scale and force update never publish a pending spec
as an applied configuration. Omit optional comparison data first when the
activity size limit would prevent recording the outcome.

For Stack creation, duplication, import, Apply and rollback, tie the encrypted
file index to the Stack and activity IDs. Keep referenced Host revisions
and managed file sets until Stack deletion. Never follow a mutable release
row or a Git branch to reconstruct an event. Capture attempted Host inputs
only if available. Show a baseline for full successful deployments and
rollbacks. Use the same access checks, private file filtering, single-file
disclosure and auditing as for saved changes.

## Stack releases

When saving settings, persist both sides of **Stack Updated** in the same
transaction. Compare Web Editor Compose text and changed Web Editor or Git
attachments by path before removing a displaced draft. Store only changed text
in the encrypted comparison tied to the Stack and event. Preserve empty,
added and deleted files. When the attachment set changes without a text
change, record that fact without disclosing file names or binding details.
Exclude private attachments on both sides before fetching their revisions
for a reader lacking access. Never resolve bindings or fetch Git content for
these comparisons. Omit Compose text and webhook secrets from the update
event. Keep the comparison until Stack removal. See the [Stack history
tests](../../src/server/tests/stacks_http/releases.rs).

Host activity snapshots include the registry ID, update behavior,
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
the import. Use the same state rules as inventory reconciliation. For an idle
Compose import, count never-started Docker containers (`created`) as stopped.
A mix of running and never-started containers is **Degraded**. Restarting or
removing containers still indicate **Pending**. Preserve active operations
and failed deployment results while containers are starting. A complete
inventory sweep also reconciles imports still marked Created while preserving
unattached drafts. On a Swarm manager, imported Compose containers remain
the source of status until conversion to native services.

The Stack view reports `imported` separately from `hasApplied`. Track the
reviewed project, service names, desired definition fingerprint and optional
Git revision until a successful full Apply. Inventory can update health
from the reviewed Docker IDs. It cannot acknowledge an Apply or establish
rollback history. A clean import leaves Deploy neutral. A files-only draft
still needs its first Deploy unless the user reviews and links existing
containers. That review records the observed health and service names in
the same transaction as the link. A later review refreshes membership
without acknowledging edits to the saved definition. Imported Swarm task
failures report Degraded so a later healthy observation can clear them.

Manual and scheduled checks may use the reviewed baseline. On Standalone,
compare service membership in detect-only mode for direct reads, Docker
events and periodic observations. Exclude stopped and paused projects.
Require a full Apply for repair and automatic deployment, including webhooks,
builds and retries. Preserve the reference across failed attempts. See
[adoption and monitoring](../content/docs/guides/adopting-existing-workloads.md#safe-initial-settings).

## Host files

Show **Browse projects** only when the selected executor reports configured
roots. Scan directories on request. Selecting a result previews that selection
through the same checks as **Load**. Typing a path or restoring an
Add Stack draft must not trigger a file read. If a separate writable bind
is missing or does not match the host directory, verified project reads
remain available. Keep creation and saves disabled for that mapping.

Record a **Stack Updated** activity for each Host file save result, even if
the pending file list is unchanged. Persist the actor and outcome counts
with the version-checked observation. Keep file paths and contents out of
the activity payload. In the same transaction, store encrypted before/after
text for confirmed changes in a Stack file revision bound to the activity ID.
Exclude unchanged, unconfirmed and unsaved files. Never infer earlier text
from a release or a later disk read. Reads never record an update.
For a mixed save, commit the settings, observation and file comparison in
one Stack update transaction after the executor confirms all writes.
If writes are incomplete or the settings transaction cannot be staged,
record the file outcome as a warning without applying settings. Never replay
file writes to retry settings. Saving does not advance the deployed reference.

For linked projects, publish new environment and configuration files without
replacement under existing project directories. Persist only confirmed
additions' paths and roles on the Host source in the activity transaction.
Check the Platform and selection before associating them. Record a warning
if the files reached disk but could not be linked. Keep these files visible
to authorized editors without changing deployment inputs until Compose
uses them. Apply the same mount and path checks on metadata and text reads.
Reject additions that would replace a required parent directory with a file.
Preserve revision checks for replacements and exclude mounted
config text from deployment comparisons. Test missing optional files,
concurrent saves, confined paths, mixed settings saves and activity privacy.

A new Host project goes through the same Stack create operation. Check
project ownership and Docker inventory before publishing files. Validate
the staged inputs with Compose, publish without replacement and capture
the host files as the initial reference. A database failure after publication
leaves the files available for linking. Never retry publication blindly.

When Add Stack detects an unmanaged Compose project, **Import Stack** validates
the current Host selection and opens the standard import confirmation in place.
Keep the loaded revision and form settings through cancellation. Validate again
on retry and submit the returned fingerprint with the same selection. A blocked
import must never fall back to Create.

**Import from host** groups discovered files by directory. Bound recursive
discovery and report partial results. Review only selected Platform roots,
including for administrators. Keep source text off the bulk endpoints.
Hide already managed projects before pagination by default. Count them
within the current directory and search. Users can show them but cannot
select them. Keep conflicts and invalid files visible.
Show 10 projects per page by default, with 20 and 50 available. Changing
page size returns to the first page. Preserve selections across pages and
filters. The header checkbox toggles eligible projects on the current page.
Only the explicit select-all action selects eligible matches across pages.
Bind the reviewed Platform, file revision and runtime fingerprint together.
Use one live Docker observation per project for states and ownership evidence.
Reject one-off containers and conflicting working directory or ordered
Compose file labels. Host deployments label each service with a fingerprint
of the Platform, Stack, project and pinned Host selection. Accept private Core
or Agent staging paths only for a single detached owner when every container
matches this fingerprint and the ordered files with known generated overrides.
For a detached owner with matching staged paths but no fingerprint, return
**Review files** without an import revision. Choosing it opens **Add Stack**
for the same actor with the project name, Platform and ordered paths filled in.
Preview the selection once through the normal Host file checks. Restoring
browser history must not repeat the read. Require individual confirmation. Recheck
ownership, paths and source identity on submission. Validate the actor's current
administrator or delegated access before reading each project. Preserve
progress across unrelated Platform changes and clear private results when
access to the selected Platform is lost. Link files alone only when Docker
and persisted inventory both confirm the project has no containers.
Use a separate Stack transaction, activity and post-commit
notification for each success. A failure leaves earlier successes intact.
The tracked task continues after a browser disconnect. A Core shutdown may
leave unstarted rows. Mark missing results as **Unconfirmed** and retry only
confirmed transient failures. See the
[HTTP tests](../../src/server/tests/stacks_http/host.rs) and
[executor tests](../../src/infrastructure/docker/src/stacks/host/tests.rs).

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
full Apply. Use the imported services and initial files for observation
until that Apply, then use the applied services and inputs. Recheck the target, file revision and membership before
automatic execution. A successful rollback uses the selected release and
leaves newer disk edits pending. See the [operator guide](../content/docs/resources/stacks/host-files.md)
and [HTTP regression](../../src/server/tests/stacks_http/host.rs).

## Protected Stack inputs

[Encrypted environment files](../content/docs/resources/stacks/sops.md) use the
same Stack sources, operation claims, deployment gates and recovery as ordinary
dotenv files. An optional SOPS selection on the spec records physical and logical
paths. An unbound selection has no credential, approval or material revision.
The Stack stores mappings once in `sops.files`. Core derives Host request
aliases from that selection. Ordinary attachments and protected files share
Compose merge handling and resolve service `env_file` paths relative to the
first Compose file unless the Host selection sets a working directory.
Host capture, Stack review and Docker input checks resolve nested YAML merges
from the inside out. Earlier mappings in a merge list take precedence.
Core validates the input structure before saving and projects
`needsSopsCredential` on detail and catalog rows. Apply and drift repair are
blocked while unbound. Automatic update checks can notify but cannot deploy,
and Git webhooks cannot queue an apply. Imports of existing workloads require
verified inputs during adoption. Binding a [reusable credential](secret-bindings.md#reusable-age-identities-for-sops)
records its material revision and a digest of approved uses. The digest covers recipients, input order, roles,
direct service consumers and project variable destinations. Ciphertext revisions
continue to drive ordinary source tracking. Credentials and plaintext are
excluded from the digest.

An unavailable SOPS review still allows unrelated settings changes on an
existing Stack. Source and mapping edits require a fresh review.
SOPS discovery, Test access and Host import previews share four review slots
separate from the four Stack operation slots. Cancelling a review releases
its slot. Shutdown cancels queued reviews.
Core checks structure before invoking the pinned CLI. Discovery and bulk review
never open identities. Test access checks the reviewed Host snapshot or the
selected Git and Web Editor inputs, including private attachments, mappings
and file order. A Git commit alone cannot identify private uploads. Unrelated
repository files are ignored. Git discovery reads the selected Compose and
project environment files from the cache, then any additional service
`env_file` inputs at the same resolved commit. It uses the full snapshot
when staged paths or aliases need collision checks or the selected paths
cannot establish the working directory. Test access, binding verification,
import and deployment retain full snapshot validation. Unpinned
imports and deployments use repository synchronization. Changing only watch
paths invalidates update observations without reopening a credential. Drift
checks use the repository, Compose paths and commit from the last successful
full deployment. A saved draft or failed rollout cannot replace that baseline.
Each encrypted attachment must be selected for
project interpolation or a service `env_file`. Compose `$$` escapes and literal
numbers and booleans do not count as project variable references.
Explicit tests return names only. Connecting a credential
verifies the selected files before persistence. Host imports check runtime
membership against the services Compose resolves during private validation.
Host Apply repeats that validation on the reviewed revision before checking
service targets. The encrypted capture may predate credential setup. The
release records the active services after Compose merges overrides and
profiles, and supplies membership for drift and image checks. Host rollback
uses the frozen membership, inputs and release credential while preserving
the live directory selection, file mappings and binding together.
Host file writes and changes to SOPS access require separate saves so approvals
always refer to the captured files. Apply checks the approved uses
against the operation snapshot before unsealing the credential, then fences its
observed material revision before dispatch. Rollback can use a rotated credential
if it still opens the original document. Ordinary revisions retain source bytes,
including ciphertext for managed uploads and Host snapshots. The operation copy
uses private staging with the original ordered project file boundaries on
Standalone and the existing namespaced interpolation path on Swarm.
Git and Web Editor check required interpolation variables after decryption.
A service-only file cannot supply project variables. Review recognizes the
configured generated Bindings file as a staged service input and rejects
collisions with both physical and logical SOPS paths.

Regression tests cover document format and limits, file collisions, service
scope, consumer changes, Host discovery and native SOPS execution. The isolated
runtime checks use the fixtures documented in [test/README.md](../../test/README.md).
