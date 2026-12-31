---
title: "Images"
description: "Pull and inspect Docker images on a Platform and remove images you no longer need."
---

Open a **Platform**, select **Docker Resources**, and choose **Images** to view images available on its Docker host.
A [Registry](/resources/registries) supplies images; this page shows the
copies stored on the host.

Use **Columns** to choose the image details shown in the list. Your choices are
remembered in this browser. On Swarm, check the **Node** before acting on an image.

Select **Size** to sort by bytes, **Update status** to group matching labels,
or **Used by** to sort by the total number of visible references across all
categories. Unavailable counts stay last in both directions.

## Pull an image

You need an online Platform, permission to pull images, and access to the
selected Registry.

1. Select **Pull Image**.
2. Choose the **Container Registry** and enter the **Image**, for example `nginx:alpine`
   with **Docker Hub**.
3. Select **Pull image** and follow the operation's progress.
4. When it finishes, find the image in the Platform's image list.

The sheet follows **Prepare → Pull → Register**. During **Pull**, Docker can
download and extract different layers at the same time. The sheet shows up to
four active layers, with a percentage for each transfer that has a known size.
During **Register**, Citadel checks Docker's inventory and saves the image record.
Wait for confirmation before using the image. Expand **Technical logs** for details.
The logs open automatically if the pull fails and details are available.

You can close the pull sheet or navigate away while Core continues the pull.
Open [Operations](/resources#follow-an-operation) to check that attempt again.
If Citadel cannot confirm the result, refresh **Images** on the target Platform
before retrying. Docker may have downloaded the image before registration finished.

Pulling downloads an image; it does not start a container or update an existing
application. Use a [Deployment](/resources/deployments#image-source) to run
it, or the owning workload's update controls to apply a newer version.

## Inspect an image

Expand **Image overview** for size, architecture, registry, and update status.
The sections below list layers, labels, and workloads that use the image.
Check which containers use an image before removing it. Tags can move to a new
image over time; the image ID identifies the local image you are inspecting.

On Swarm, pay attention to the Node associated with an image. An image present
on one Node is not necessarily available on every Node. Node-specific inventory
supports inspection; it does not offer arbitrary image deletion on that Node.

## Check for updates

Use **Updates available** beside **Pull Image** to show images with at least one
fresh detected tag update. It works alongside search and excludes stale-only,
failed, and unchecked results. Select it again to show all images.

The **Update status** column uses a compact status icon and label. Hover, focus,
or tap it to see cached results for each tag, check times, and errors. The check
dialog and status card use the same result explanation. Expand **Technical details**
to inspect configuration and manifest digests; these are hidden by default.
The same indicator appears as an icon in **Image overview**. Select an image
and choose **Check for updates**, or use the action in the image page header. Choose the
exact tag and an authorized matching Registry. Checks fetch metadata only; they
do not download layers or redeploy workloads. Opening the table does not contact
registries. A manual check requests a fresh observation.

If the image has no associated Registry, a successful manual check remembers
your selection when you have the Platform's **Pull** permission. Future checks
and **Pull latest** can reuse it. Failed or inconclusive checks do not save the
selection, and checking with another Registry does not replace an existing
association. Read-only users can check for updates without changing the image's
Registry.

Citadel automatically checks tagged images on online standalone hosts every two
hours. A background scan runs every minute to pick up newly inventoried images
and tags, including images pulled by Deployments or Stacks. Large inventories
and unavailable registries can delay a sweep. Checks use the associated Registry,
a previously selected matching Registry, or a single matching configured Registry;
with none configured they try anonymously. Ambiguous Registry choices require a
manual check. Untagged, digest-pinned, and Swarm node-local images are excluded.

After a pull, Citadel checks the downloaded image again. If the metadata check
fails, the pull remains successful and the background scan can retry the check.
Scheduled checks never pull images or redeploy workloads.

A tag on a locally built image is not proof that it exists in a Registry. For
example, `citadel-agent:local` resolves to `docker.io/library/citadel-agent:local`.
An unpublished or private reference can return an access-denied or not-found
result. Publish the image under its intended repository/tag and select matching
Registry credentials before checking it. A tag named `local` is not automatically
excluded: published tags with that name can still be checked.

**Up to date** means the selected image matches the registry tag for this host.
**Update available** means the tag has different image content for this host,
not necessarily a newer software version. Changes only for other architectures
do not count as an update. If required registry metadata is unavailable, Citadel
cannot determine whether an update is available.
For multiple tags, open the status summary to see each result. Failed checks retain
the previous successful observation separately. Results survive Core restarts and become stale after one day without a successful
check; stale inventory cannot appear currently up to date.

Choose **Pull latest** to start pulling that exact tag on the current host and
open the progress sheet directly from the Images list or image details. Moving
between these views keeps the same progress sheet and pull request running.
Images with multiple tags ask which tag to pull.
For example, pulling `postgres:17` keeps `17`; it does not choose `latest` or
another major version.

**Pulling a newer image alone does not update workloads that use it.** Existing
containers keep their current image. Deployments, Stacks, and Swarm Services
continue to follow their own update settings: **Notify Only** reports available
updates, while an enabled automatic deployment policy can apply them separately.
Otherwise, update or redeploy the owning workload yourself.

An image can show **Up to date** while a workload still shows **Update available**:
the host has downloaded the new image, but the workload is still using the old
one. Pulling does not clear the workload's update status. See
[Update applications](/guides/application-updates) for checking, applying,
and automating workload updates.

Citadel uses the image's associated Registry when it matches and you can access
it, otherwise a single authorized matching Registry. With no matching Registry,
it tries anonymously; a configured Registry is not required for public images.
Multiple matching Registries require a choice in the progress sheet. If a pull
fails, the sheet lets you select Registry credentials and retry, or open Registry
settings to configure them. Retries are explicit; Citadel does not retry a failed
pull automatically.

Local, Direct, and Edge standalone hosts support metadata checks. Missing comparison metadata shows **Cannot determine**. Registry metadata
reads require verified HTTPS; registries that need insecure HTTP, unsupported
authentication redirects, or ambiguous platform metadata cannot be compared.
Swarm-node image inspection and usage remain available, but node-local checks and
contextual pulls are unavailable under the current Agent restrictions.

## Find image references

The **Used by** column summarizes known containers and managed workloads you can
read. **None found** means no known references were found; partial coverage is
marked. Open **Workloads using this image** in image details to see the references.
With realtime enabled, the open view refreshes when a workload changes. You can
also select **Refresh references**. On Swarm, observed containers belong to the
selected Node.

Use **More references** in image details to continue through large inventories.
A page without matches can still offer more references to check;
it does not mean the remaining inventory has no references.

Saved tag references describe configuration; they do not prove which image a
running container uses. Coverage is partial for Git, variable-dependent Compose,
build references, and historical releases. Digest matching requires repository
digests in inventory; the standalone inventory does not yet persist them.
No known references is not a guarantee that deleting an image is safe.

## Remove an image

Select the image, choose **Delete**, and type the requested confirmation.
For a single image, enter its name (or its ID if no name is available).
For bulk deletion, the dialog lists the selected images and asks you to enter
**Delete**. Click the bold confirmation text to copy it.
Delete is disabled for images used by containers. Keep images needed by an offline recovery procedure. Removing a local image does
not remove it from its Registry.

Deletion from the list and image details is non-forced and does not prune untagged
parent images. Known container references, including stopped containers, block
the action. Refresh stale inventory before deleting. Docker can still reject
removal if usage changes or the image has multiple tags; Citadel does not retry
with force or automatically remove all tags.

**Unknown** usage means the image inventory is stale. Wait for the Platform
or Node to reconnect and refresh inventory before deleting.

Citadel checks live container usage for the entire selection before removing
the first image. It checks each remaining image again just before removal.
Saved Local image Deployment dependencies also block non-forced deletion, even
when you cannot read the owning Deployment; hidden workload names are not exposed.

If Docker rejects a later removal or permissions change, earlier removals
still apply. Check the reported count and refresh inventory before retrying.
Pulling a newer image moves its tags in the
inventory while preserving the old local image and its saved dependencies.

If a pull fails, read the operation error and check the image name, tag, Registry
credentials, and network access from the target Docker host. See
[Container Registries](/resources/registries) for authentication
and private Registry setup.
