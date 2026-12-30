---
title: "Swarm Services"
description: "Configure, deploy, scale, and monitor independently managed Docker Swarm Services."
---

A Swarm Service stores the desired configuration of one application managed by
Docker Swarm. Use **Swarm Services** for independently managed Services; use a
[Stack](/resources/stacks/swarm) when several Services belong to one Compose
application. Connect a [Swarm Platform](/resources/platforms/docker-swarm)
before creating a Service.

For a storefront release, see how to [scale up, roll out a change and
maintain a worker](/use-cases/operate-docker-swarm).

If the Platform requires non-root tasks, enter a numeric non-root UID in **User**.
Enable **Read-only root filesystem** when the application can run with only its
explicit writable mounts. Both settings apply to every replica.

## Environment and configuration files

When adopting a Service, finish adoption before adding files or loading an environment file.

Under **Config → Environment**, choose **Load .env** or paste [environment assignments](/guides/variables-and-secrets#load-an-environment-file). Values like `APP_ENV=production` stay literal. Define references like `${LOG_LEVEL}` in **Bindings** before a full Apply. For services belonging to a Stack, edit the Stack instead.

In **Config → Configuration Files**, select existing Docker Configs or choose **Add configuration file** to enter a filename and an absolute task destination. For uploaded files, use **Edit file location** to review the destination. Save first. Full Apply creates a versioned Docker Config and requires Platform Write. Scaling and Force Update do not publish pending file edits. Keep earlier versions while old tasks or rollback specifications refer to them. Use a Secret for sensitive material.

In a Citadel-managed configuration file, enter `${NAME}`, expand **Variable references** and select **Link variable**. Configuration files support [variable links](/guides/variables-and-secrets#environment-and-configuration-files) only. A full Apply reads current values and creates a new Docker Config if the text changes. Existing external Docker Configs remain unchanged.

### Encrypted environment file (SOPS)

For a Service managed independently of a Stack, you can load one age-encrypted dotenv file up to 512 KiB. Follow the [SOPS guide](/guides/sops) to create a sample file.

1. In **Config → Environment**, choose **Load .env** and select the encrypted file. Save the Service.
2. Open **Bindings → Add Binding → Encrypted environment file (SOPS)**. Select an [age credential](/resources/credentials#import-an-age-credential-for-sops), check the verified key count and select **Add binding**.
3. **Apply** the Service. Every task receives every key as a literal environment variable. Leave those names out of the regular Environment tab. Duplicate names block Apply. The file cannot supply configuration file templates.

The encrypted tab shows the original upload, including any unencrypted fields. Preview, replacement and removal require a personal account with Service Write, Resource Bindings and Platform Read. Keep a copy of the file. Browser drafts and duplicated Services omit it.

After replacing a file, reconnect the credential. After rotating the key, test access and save the binding again. Disconnecting leaves the file in place and blocks full Apply until you reconnect or remove it. **Scale** and **Force Update** continue to use the live Service definition.

Docker stores these values in the Service environment. Anyone with sufficient access to the manager or the task process can read them. For applications that read secrets from files, consider Docker Swarm Secrets.

## Health

The **Health** icon in the table and beside **Backup** shows the current tasks'
container health. Hover or select it for counts, missing replicas and coverage;
**View details** opens a container's existing history and diagnostics. History
requires Platform access, and probe details retain the Inspect permission.

Only current tasks contribute, using observations from each task's exact node.
Historical failed tasks do not keep a recovered Service unhealthy. Missing or
stale observations cannot produce **Healthy**. Intentionally scaling a replicated
Service to zero shows **Not running**; a global Service with no observed capacity
has unknown coverage. Pending edits do not change the applied replica baseline.

Updates arrive automatically. The **Health** filter can match multiple categories in
a mixed Service. Hiding **Health** in **Columns** also hides and pauses its filter.
Large detail lists show up to 200 containers, with failures first; counts still
cover all current tasks. Health does not change Apply completion or rollout rules.

## Manage A Swarm Service

Open Citadel's **Swarm Services** page, create a Service, and choose a Docker
Swarm Platform. Configure the image, task command and environment, replicated
or global mode, networks,
published ports, storage, Swarm Secrets and Configs, placement, resources,
health, restart, rolling-update policy, and Docker Service labels. Under **Advanced → Labels**, enter labels
as `KEY=value`, one per line. The `com.citadel.*` namespace is reserved for
Citadel ownership and operation metadata. Saving creates Citadel desired
state; it does not contact Docker until you select **Apply**.

After saving, the Service header shows the Platform and its status, the
configured image, scheduling mode, and **Published ports**. Hover over or
select a port to see the mappings Swarm currently reports. The header compares running
replicas or global Tasks with the current target reported by Swarm. A dash
means Citadel doesn't have a current count.

You can't move a saved Service to another Platform. You can change the
scheduling mode in **Config** until Swarm creates the Service. For replicated
Services, you can still adjust **Replicas** after that.

**Apply** pulses for a new Service or pending configuration changes. Adopting an existing Service alone leaves the button neutral. The reminder pauses while the Platform is offline or [bindings need review](/guides/variables-and-secrets#after-changing-a-binding).

If Docker rejects the first attempt, save your correction and select **Apply** again. If Citadel reports an unknown outcome or an ownership conflict, the button stops pulsing. Check the Service in Docker Swarm and review **Activities** before retrying.

Renaming a Service changes its display name in Citadel. The Docker name stays the same, so a rename alone does not require **Apply**. An available image update also highlights **Apply**.

Under **Environment**, enter one assignment per line. Use a literal like
`LOG_LEVEL=info` for non-sensitive values. **Variable references** lists the
variables and secrets used by the tasks. Select a line number to jump to a
reference.

Use `KEY` to inject a binding with the same name, or
`KEY=${OTHER_KEY}` to map another binding. Unknown references are marked in the
editor and Apply rejects them before contacting Docker. Only referenced
bindings are injected into the Service tasks. The Apply progress sheet reports
when binding resolution starts and summarizes the variables and secrets used;
secret values are never displayed.

Do not add Docker's reserved `ingress` Network to a Service. Swarm manages it
automatically for ports published in Ingress mode. Citadel excludes it from
Network selections. If a saved Service configuration contains it, remove it
before applying.

After the first Apply, use:

- **Duplicate** to choose **Configuration only** or **Configuration + data**,
  then review and create a separate, undeployed Service;
- **Apply** to send the complete saved configuration to Docker;
- **Scale** to change the replica count of a replicated Service;
- **Restart Tasks** to recreate the Service's Tasks without changing its image
  or configuration;
- **Check for updates** to compare an applied external tagged image with its
  Registry digest;
- **Delete** to remove the Docker Service and then its Citadel record.

Apply, Scale, and Restart Tasks send invisible keepalive data during quiet rollout
periods to keep the progress connection active. Closing the progress sheet does
not cancel a claimed operation; check the Service status and activity history
before retrying after a connection failure.

In **Activities**, open **Swarm Service Applied** to review the recorded
configuration. When a previous configuration is available, choose **Changes**
to see which sections changed. The **Config files** tab lists file metadata.
Failed Apply events include the attempted configuration when available.

The progress sheet lists advisory policy findings separately from the rollout
result. Expand **Technical logs** to see the original messages. The logs open
automatically on failure when details are available.

**Rollout in progress** means the manager accepted the operation. If a task
fails later, check **Activities** for the reported cause. For a published port
conflict, choose a free published port, keep the target port unchanged and
apply the Service again. If Docker accepted the Service before the rollout
failed, Citadel uses the recorded Docker service ID to update it on retry.

Global Services cannot be scaled by replica count. Scheduling mode cannot be
changed after the first successful Apply; create another Service when you
need to change between replicated and global mode.

### Duplicate

The same **Duplicate** options are available on the resource page, in each list
row's action menu, and under **More** in the floating action bar when one Swarm Service is selected.
Choosing **Configuration + data** from the list opens the copy wizard on the
source resource's page. Unavailable data copies show a reason.

**Duplicate → Configuration only** opens a prefilled form. Select **Review & create**
to check shared resources, then **Create copy** to save the Service without deploying it.
Automatic updates and webhooks are disabled. The source Service is unchanged.

Configuration only does not copy volume contents. Mounts, networks, secrets, configs and placement
constraints remain references that need review before Apply. A local volume
name identifies different storage on different Swarm nodes; duplication does
not move that data or change placement to follow it. No tasks, history or access
grants are copied.

**Duplicate → Configuration + data** guides you through naming the copy,
choosing current data or existing backups, and reviewing the new volumes. Current
data needs no backup policy; confirm source consistency first. This requires one replica
pinned to one exact `node.id`. Current-data copies stay on that node and Platform.
Existing S3-compatible backups can restore to another Swarm Platform and a selected
Ready, Active node. The copied Service is pinned to the destination node; networks,
secrets and configs are matched by name and must already exist there. Global,
multi-replica and unpinned Services are blocked because a local volume name does
not identify one storage location across nodes. See
[Copy a workload with data](/resources/backups#copy-a-workload-with-data).

### Backup storage

Swarm service storage policies include supported local Docker volumes and bind
mounts discovered from current Tasks on their exact owning Nodes. Host paths
require Platform write access for both configuration and execution. Review the
source preview and discovery warnings. Tmpfs, nested mounts, system/runtime paths,
and writable layers remain excluded. See [Backups](/resources/backups).

Use the **Backup** filter to find resources by coverage status. Open the **Backup**
icon for policy details. See [Backup coverage](/resources/backups#coverage-on-resource-pages)
for status meanings; a successful manual backup alone does not mean scheduled
protection is active.

## Scale A Replicated Service To Zero

Docker Swarm Services do not have a container-style **Stop** operation. Swarm
continuously tries to maintain each Service's desired state. To intentionally
run no Tasks while keeping a replicated Service available for later use, scale
it to zero replicas.

Scaling to zero stops all active Tasks but keeps the Service definition,
configuration, ownership, Networks, Secrets, and Config references in Swarm.
Scale it above zero to let Swarm create Tasks again. Treat this intentional
state as **Scaled to zero**: it is not a failed Service and it is not the same
as deleting the Service.

Only replicated Services support this operation. A global Service is scheduled
once on each eligible active Node and cannot be scaled by replica count. If a
global Service has no running Tasks, inspect its Nodes, placement constraints,
and Task errors instead of treating it as intentionally stopped.

Do not confuse a Service scaled to zero with an unhealthy Service whose desired
replica count is greater than zero. The latter still asks Swarm to run Tasks and
is reported as progressing, degraded, or failed according to its current Task
and rollout state.

## Inspect a running Service

**Config** stores desired state. **Runtime** shows the current Service summary
and Tasks. Use the view dropdown to switch between **Logs**, **Inspect**,
**Terminal**, and **Stats**. Stats shows memory, CPU, network, and disk I/O across
the Service's replicas, with up to seven days of history. A partial-statistics
warning indicates missing current Node or Task measurements. Open an individual
Task to inspect its runtime data.

Under **Inspect**, expand **Processes** and choose a running Task to see its
container's processes on the owning Node. The same section is available in an
individual Task's Inspect tab. Process reads require Platform Read and Inspect
permission; the list updates live only while expanded.

## Check for image updates

External tagged images support **Disabled**, **Notify only**, and **Auto
deploy** update behavior. Disabled Services are not scanned in the background,
but an authorized manual check remains available after the first Apply.
For an adopted Service, select **Track tag** to check for updates before
Apply when Docker reports both a tag and a digest. Citadel must be able to
verify the original Service and image. Automatic deployment, **Scale** and
**Restart Tasks** require a successful Apply.
Digest-pinned and build-produced images do not support Registry update checks.

| Update action | Required capability |
| --- | --- |
| Scheduled **Notify only** check | Included in Community |
| [Webhook check](/guides/webhooks#managed-swarm-service-webhooks), even for **Notify only** | `Automated Operations` |
| **Auto deploy** after a scheduled or webhook check | Both `Automated Operations` and `Operational Guardrails` |

An external tagged Service can also expose a resource-owned webhook. GitHub,
GitLab, and Generic / CI callers use the same listener infrastructure as other
Citadel resources. A Service webhook runs the normal image check: **Notify
only** reports changed content for the Service’s task platforms, while **Auto deploy** starts the durable Apply
path only when an update exists. Generic / CI callers must send the configured
shared secret as an `Authorization: Bearer` header. Build-backed Services use
their Build Project webhook instead. This resource-owned shared secret is not a
Citadel user access token.

Scale and Restart Tasks keep the currently applied image even if its source tag
has moved. Apply resolves the current tag digest and performs the image update.

## Understand Service Ownership

A native Swarm Service can pin its own protections and resource ceilings. Stack-managed services inherit their Stack policy. See [workload overrides](/resources/platforms/security#workload-overrides).

The Services page distinguishes:

- **Unmanaged** Services;
- Services belonging to an **External Docker Stack**;
- **Citadel Service** observations linked to a managed Service;
- Services carrying invalid or conflicting Citadel ownership labels.

This Platform page is observed inventory, so it does not show an **Add Service**
button. Create a new managed Service from Citadel's **Swarm Services** page.

An unmanaged Service displays an unlink icon and offers **Adopt Service** from
its row, detail page, and **More** in the floating action bar. On small screens,
open **Actions** instead of **More**. Adoption opens a reviewed
managed-Service draft and links the saved Citadel Service to the existing
Docker Service without changing Docker. The first later Apply updates the same
Docker Service and establishes Citadel ownership labels. Services belonging to
an external Docker Stack cannot be adopted individually.

The Containers page groups manager-local Docker Stack Task containers under
their Stack namespace. The namespace row offers **Import Stack** when the
Stack is external or its previous Citadel owner no longer exists. Individual
Task containers remain read-only because Docker Swarm owns their lifecycle.

Citadel shows only current Swarm runtime containers in this view. Docker keeps
exited Task containers for diagnostic history, so Docker Desktop may show more
containers than Citadel when automatic pruning is disabled or when the
containers are local to a worker Node.
Citadel excludes exited, dead, and removing Swarm Task containers from Stack
membership and health calculations. The default Platform setting also deletes
bounded batches of that history from the connected manager and covered workers
during container synchronization.
Stopped Docker Standalone and Compose containers remain visible because they
are current workloads rather than immutable Swarm Task history.

Observed Docker labels never grant Citadel write ownership by themselves. When
valid Citadel Service or Stack labels reference an owner that no longer exists
in the current database, Citadel reports the workload as recoverable and offers
the normal reviewed **Adopt Service** or **Import Stack** flow. The action checks
the referenced owner again before saving. Invalid, conflicting, mixed, or
still-owned metadata remains read-only. The first later Apply replaces the old
ownership labels with the new Citadel owner. Stack-owned Services remain
read-only from Platform inventory; change their desired state through the
owning Stack's **Config** tab and **Deploy** or **Redeploy** action.

## View Service And Task Logs

Open a Service or Task detail page to view its latest Docker log tail. Log
access for inventory resources requires Platform Read plus Logs. A managed
Service requires Service Read plus Service Logs and visibility of its Platform.
The Platform must be online.

The current viewer is a snapshot, not a follow stream. Citadel requests at most
200 lines and materializes at most 1 MiB for one response. It closes the Docker
response stream on completion, cancellation, or failure. A truncation notice
appears when the byte limit is reached.

Service logs use the connected manager's Docker Service logs endpoint. Task
logs use the running Task's container on its owning Node and require current
node coverage. The Docker logging driver must support the corresponding log
read operation. If retrieval fails, use the logging driver's external destination.

## Open A Task Terminal

Open a running Task and select **Terminal**. Terminal access requires Platform
Read plus the Terminal permission. Docker exec is node-local, so Citadel opens
the terminal through the exact owning Node data source. A Task on an uncovered,
offline, stale, or unsupported Node remains visible but cannot open a terminal.

The same Task selector is available in a managed Service's **Runtime** tab.
Running Tasks on covered Nodes can be selected; Tasks without a usable owning
Node data source are shown but disabled.

## Permissions

Managed Services require visibility of their Platform, plus:

- Swarm Service Write to create or edit desired state.
- Swarm Service Read plus Apply to create, update, or restart Tasks.
- Swarm Service Write plus Apply to scale a replicated Service.
- Swarm Service Execute to delete a managed Service.
- Swarm Service Read plus Logs to read managed Service logs.

Task terminals require Platform Read plus Terminal and current coverage of the
owning Node. The API enforces permissions for each operation.

## Troubleshooting

For connection and inventory problems, see [Swarm Platform troubleshooting](/resources/platforms/docker-swarm#troubleshooting).
For unavailable Task logs, statistics, or terminals, check
[Cluster node coverage](/resources/platforms/docker-swarm#understand-cluster-node-coverage).

Manage Task lifecycle through its Service or Stack. Citadel does not offer
direct start, stop, or restart actions on individual Swarm Tasks.
