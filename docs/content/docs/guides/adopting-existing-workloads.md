---
title: "Adopt existing workloads"
description: "Bring supported Docker containers, Compose projects, Swarm Services, and Swarm Stacks under Citadel management."
---

Citadel can bring existing Docker Standalone containers, Compose projects,
individual Docker Swarm Services, and complete Docker Stack namespaces under
management without changing them during adoption or import.

Start with the Docker object that owns the workload. On Standalone,
check for a Compose project. On Swarm, check for a Docker Stack namespace.

```mermaid
flowchart LR
    accTitle: Choose how to bring a running workload into Citadel
    accDescr: Import a Compose project or Docker Stack as a Stack. For an independent workload, adopt the container on Standalone or the Service on Swarm.
    Host{Platform?} -->|Standalone| Compose{In Compose?}
    Host -->|Swarm| Swarm{In a Stack?}
    Compose -->|No| Container[Adopt<br/>Container]
    Compose -->|Yes| Import[Import<br/>Stack]
    Swarm -->|Yes| Import
    Swarm -->|No| Service[Adopt<br/>Service]
```

[Adopt Container](#adopt-a-standalone-container) and [Adopt Service](#adopt-a-docker-swarm-service)
manage one workload. **Import Stack** brings in the whole [Compose
project](#import-a-compose-project) or [Swarm Stack](#import-a-docker-swarm-stack).
All four paths are available in every Citadel edition.

Individual Docker Swarm Task containers cannot be adopted. Use their owning
Service or Stack for lifecycle changes; covered Tasks still support inspect,
logs, statistics, and terminals.
On a Swarm Platform, Citadel groups Task containers by their Docker Stack
namespace. Select the namespace row to import the complete Stack. Exited Task
containers retained by Docker are historical and are not included in that
group. By default, Citadel deletes bounded batches of that history from the
connected manager and covered workers during synchronization. Docker Desktop
may still display history on uncovered or unavailable Nodes, or when pruning
is disabled in the Swarm Platform's Config tab.

## Bring an existing application into Citadel

Adoption creates a managed configuration from a workload already running in Docker.
It does not recreate that workload during onboarding.

1. Open the application's Platform and find the container or Compose project.
2. Choose its adoption or import action and review the generated configuration.
3. Check image references, ports, mounts, and any settings that could not be recovered.
4. Save the reviewed adoption. Check that Citadel now shows the managed workload.
5. Deploy later, after confirming that the saved configuration can reproduce the application.

Keep a backup and the original source configuration. A later deployment can
replace containers. Swarm Services and Swarm Stacks have their own supported
management flows; the limits below explain what can be adopted.

## What Adoption Changes

Adoption saves a Citadel configuration and links it to the running workload.
It does not restart, recreate, rename, relabel, or deploy Docker resources.
Review the configuration before a later deployment can apply it.

## Adopt A Standalone Container

On the **Containers** page:

1. Open the actions for an unmanaged standalone container.
2. Select **Adopt Container**.
3. Review the generated Deployment configuration.
4. Resolve any warnings or required values.
5. Select **Adopt Container** and confirm.

Citadel opens the normal add Deployment page instead of placing the complete
form in a dialog. The Platform is fixed because the running container already
belongs to that Docker host.

After adoption, Citadel opens the Deployment page and displays the existing
container and its current state. You do not need to deploy it again merely to
complete adoption.

## Review The Generated Configuration

Citadel reads the current Docker configuration and pre-fills the settings it
can manage, including:

- image
- published ports
- named volumes and bind mounts
- networks
- command
- environment variables
- restart and stop behavior
- CPU and memory limits
- user labels

Review the draft before adopting it. Docker supports settings that may not yet
exist in Citadel's Deployment form. Citadel blocks adoption when an unsupported
setting would make a later Redeploy materially change the workload without a
clear representation.

Host bind mounts are Platform-specific. Confirm that every source path is
intentional and remains available on the Docker host.

If Docker has pruned the container's original image, Citadel leaves the
**Local Image** field empty and asks you to select a synchronized replacement.
You can select a synchronized local image or an external image from the same
repository as the container's original image. Adoption does not pull an external
image or restart the container, but future redeployments use the replacement.
Citadel inspects local replacements before adoption and blocks incompatible
process defaults. A build image cannot replace a missing original image during
adoption because selecting a build project does not guarantee that an inspectable
artifact exists on the target Platform.

For both containers and Swarm Services, Citadel resolves an external image
using the selected Registry's host and namespace. With Docker Hub scoped to
`acme`, entering `redis:8` selects `docker.io/acme/redis:8`. You can adopt a
workload running `docker.io/acme/redis:7` this way. For the official
`docker.io/library/redis:7` image, select a Registry that covers `library`.

## Environment Values And Secrets

Docker inspection can contain passwords, tokens, and other sensitive
environment values. Citadel does not reveal those values in the adoption
draft.

For standalone containers, **Import detected values as Citadel secrets** starts
on when Citadel can import every sensitive value. Review the count before
confirming adoption. If a name matches an inherited binding, review the listed
names and confirm the override. If a source changes, reload the draft and
review the bindings again. API clients pass the draft’s `inheritedRevisions`
when confirming those overrides.

![Adopt container with one sensitive value detected and Import detected values as Citadel secrets enabled](../../../public/screenshots/container-adoption.png)
![Adopt container with one sensitive value detected and Import detected values as Citadel secrets enabled](../../../public/screenshots/container-adoption-dark.png)

On confirmation, Citadel reads the values directly from the container, encrypts
them as Deployment secrets and stores references such as `NAME=${NAME}` in
the Deployment definition.

If you leave the option off, replace each masked value with an existing
binding or remove the variable if the application no longer needs it.
Use literals only for non-sensitive values because the Deployment definition
stores them as plain text.

Citadel never stores the displayed masking value as the real container
configuration.

## Import A Compose Project

A container with Docker Compose project membership cannot be adopted as a
standalone Deployment. Import the complete project as one Stack so its
services, networks, and volumes remain a coherent unit.

For [Host files](../resources/stacks/host-files.md), you can start on
**Add Stack**. Load the Compose file, choose **Import Stack** and confirm
with the Compose project name, even if the Stack display name differs.
To [import several projects at once](../resources/stacks/host-files.md#import-several-projects)
from configured directories on a Linux Standalone host, choose **Stacks → Import from host**.

From a Compose container or unmanaged project group:

1. Select **Import Stack**.
2. Choose **Web Editor** or **Git** as the authoritative Compose source.
3. Supply the Compose file or select the repository and Compose paths.
4. Leave **Import detected values as Citadel secrets** off. Compose import
   cannot copy secrets from running containers.
5. Select **Import Project** to compare the source with the running services.
   To inspect **Source comparison**, close the confirmation dialog. Select
   **Import Project** again when ready, enter the project name and select **Import**.

![Compose import with secret import switched off and both running services matched to the selected source](../../../public/screenshots/compose-import.png)
![Compose import with secret import switched off and both running services matched to the selected source](../../../public/screenshots/compose-import-dark.png)

Citadel does not reconstruct Compose YAML from running containers. Docker does
not retain enough information to recover variables, profiles, anchors, build
configuration, comments, and other source details reliably.

A service match alone does not verify credentials. For a reference such as `TOKEN=${APP_TOKEN}`, set up `APP_TOKEN` in
[Bindings](/guides/variables-and-secrets#supply-a-secret-to-an-application)
before the first redeploy.

The imported Stack keeps the detected Docker Compose project name. On a Docker
Standalone Platform, a later deployment targets the existing Compose project instead
of creating a second set of containers.

On a Docker Swarm manager, a regular Compose project can also be imported from
its parent row in **Containers**. Citadel validates the selected source against
the running project and the Swarm compatibility rules before it creates the
Stack. The import itself remains database-only and leaves the Compose project
running.

The first **Deploy** performs the conversion. Citadel stops the Compose
project without deleting named volumes, then runs `docker stack deploy` with
the reviewed source and the same project name. Plan for downtime. If Compose
shutdown is incomplete or Docker rejects the deployment command, Citadel starts
the original Compose project again from the reviewed source and reports the
recovery result. If Docker accepts the command but the Swarm rollout later
fails, Citadel leaves the Swarm Stack in place and reports the failed Service or
Task for correction.

## Adopt A Docker Swarm Service

On a Swarm Platform's **Services** page, an unlink icon identifies a Service
that is not managed by Citadel. Choose **Adopt Service** from its row or detail
page. You can also select the Service and open **More → Adopt Service** in the
floating action bar, or **Actions → Adopt Service** on a small screen.

Citadel opens the standard Service form with the current Docker configuration
pre-filled. Review the generated settings and warnings, then select the
Registry Citadel should use for the existing external image. The selected image
must refer to the same repository as the running Service image.

Citadel masks environment values whose names look sensitive. Replace each
masked value with an intentional value or Citadel binding before confirming;
the original Docker value is never sent to the browser.

Confirming adoption creates the Citadel Service and links it to the exact Docker
Service ID. It does not update, relabel, restart, or recreate the Docker Service.
The first **Apply** updates that same Service and establishes Citadel's
normal ownership labels.

Citadel does not offer **Adopt Service** for stale inventory, Services already
managed by Citadel, Services with conflicting ownership metadata, or Services
that belong to a Docker Stack. Import a Stack-owned Service with its complete
namespace instead.

## Import A Docker Swarm Stack

On a Swarm Platform, **Import Stack** is available from either an external
Docker Stack Service on the **Services** page or its namespace row on the
**Containers** page. Both entry points open the same namespace-wide review;
individual Services and Task containers cannot be imported separately.

1. Select **Import Stack** for one external Docker Stack Service or Stack
   namespace row.
2. Choose a Web Editor or Git source containing the authoritative Compose
   definition.
3. Review the complete Service and resource comparison.
4. Resolve source mismatches or ownership conflicts.
5. Confirm the import.

Docker does not retain the original Compose source, interpolation inputs, or
repository revision, so Citadel never reconstructs them from running Services.
The selected source is validated with the normal Swarm compatibility checks.

Import links the complete namespace without changing its running Services. If
the namespace changes during review, import is rejected; review it again before
retrying.

The first later **Deploy** targets the reserved namespace and establishes normal
Citadel ownership labels. Review that deployment carefully: the selected Compose
source is authoritative and may update or remove runtime definitions that do
not match it.

## Safe Initial Settings

An imported workload can be **Healthy** before Citadel has deployed it.
If you ran `docker compose create` without starting the containers, the
imported Stack shows **Stopped**. You can check for image updates before
starting it. On Docker Standalone, users with Stack **Execute** permission
can **Start** or **Stop** the imported containers before the first deployment.
These actions keep the existing images and container settings.

**Deploy** stays available. A new import alone does not prompt you to deploy.
If you create a Stack from files without linking running or stopped containers,
it still needs its first deployment.

You can monitor these workloads before deploying them.

- **Standalone Deployment** — Select **External**, the original image tag and a
  registry you can read. Citadel checks the image on the linked container.
  A temporary registry outage leaves the last verified image in place.
- **Swarm Service** — Use **Track tag** when Docker reports a tag and digest.
  Citadel checks the digest on the adopted Service while its identity and
  runtime configuration still match. **Scale** and **Restart tasks** require
  the ownership labels added by the first successful deployment.
- **Stack** — Select a registry to check tagged images. Citadel verifies the
  imported containers or services and uses their actual image tags, including
  tags supplied by Compose variables. If Docker lists only an image ID,
  Citadel checks the original tag recorded on the container. You can check
  for updates without pulling the image or redeploying. For Git, Citadel
  compares the branch with the revision reviewed at import. Older imports
  without a matching revision need a successful deployment to establish one.

Choose **Check for updates** for a manual check or **Notify only** for scheduled
checks. A digest alone cannot identify a tag to track. On Docker Standalone,
Stack drift detection starts in **Detect only** and compares the services
present at import with the current containers.

## The first Deploy or Redeploy

Automatic deployments and Stack drift repair require a successful first
deployment through Citadel. This includes deployments triggered by webhooks
and builds. You can start the first deployment from the dashboard or the API.

For Stacks, the first deployment must cover the entire Stack. Citadel then
uses the deployed configuration for future checks. Importing a Stack alone
creates no deployed release or rollback target.

The first **Redeploy** of an adopted Deployment may recreate its
container from the saved Deployment definition.

The first **Deploy** of an imported Standalone Stack may update or recreate
containers so they match the authoritative Compose source. For a regular
Compose project imported on a Swarm Platform, the first deployment stops Compose and
deploys the source as a native Swarm Stack as described above.

The first **Apply** of an adopted Swarm Service may roll out Tasks so the
running Service matches the reviewed Citadel configuration.

Before selecting **Deploy**, **Redeploy**, or a Swarm Service's **Apply**:

1. Review images, ports, mounts, networks, variables, and lifecycle settings.
2. Confirm that required Citadel variables and secrets resolve successfully.
3. Back up important named volumes.
4. Schedule downtime when the workload cannot tolerate container recreation.

Deleting the resulting Deployment or Stack follows normal Citadel behavior and
can delete its managed runtime containers.

## Eligibility

Citadel offers adoption only when:

- the container is not already managed
- the container is not a Citadel System container
- the Docker Platform is connected
- the current user can inspect the Platform and create the target resource
- the runtime configuration can be represented safely

For a Swarm Service, the inventory must also be current, the Service must not
belong to a Docker Stack, and no Citadel Service may already own its Docker
Service ID.

A standalone Swarm Service with valid Citadel Service labels can be recovered
through **Adopt Service** when the referenced Service no longer exists in the
current database. Citadel removes the stale reserved labels from the reviewed
configuration and checks the old owner again before saving.

Citadel Core, PostgreSQL, Agent, and Edge Agent containers are System
containers and cannot be adopted.

Compose projects whose containers consistently reference the same Citadel
Stack ID can be recovered when that Stack no longer exists in the current
database. Citadel rejects the import when the referenced Stack still exists,
the labels are malformed, the project mixes labeled and unlabeled containers,
or its containers reference different Stack IDs.

Docker Swarm Stacks follow the same rule at Service namespace scope. Every
Service must reference the same missing Citadel Stack ID, or every Service must
be unmanaged. Mixed, malformed, conflicting, or still-owned namespaces cannot
be imported. The first later deployment replaces stale Stack labels on the linked
Services and permits only their referenced namespace resources during that
transition.

Standalone containers with Citadel ownership labels remain ownership
conflicts and cannot be adopted as new Deployments.

## External Container Recreation

Citadel links an adopted standalone Deployment to the exact Docker container
ID that was reviewed.

If another tool deletes and recreates that container, Docker assigns a new ID.
Citadel cannot safely assume that the new container is the same workload. The
replacement appears unmanaged and must be reviewed again.

Compose Stacks receive current Citadel ownership labels through the normal
Stack deployment process after import or orphan recovery.

## Permissions

Standalone adoption requires:

- Deployment Write permission
- Platform Read permission
- Platform Inspect permission
- access to referenced images, registries, tags, variables, and secrets

Compose import requires:

- Stack Write permission
- Platform Read permission
- Platform Inspect permission
- access to the selected Git Repository and other referenced resources

Swarm Service adoption requires:

- Swarm Service Write permission
- Platform Read permission
- Platform Inspect permission
- access to referenced Registries, Networks, Secrets, Configs, tags, variables,
  and secrets

Apply permission is not required merely to adopt or import because the
operation does not change Docker runtime resources.

## Troubleshooting

**The adoption action is not visible**

The container may already be managed, belong to Compose, be a System
container, or require permissions you do not have.

**The draft says the container changed**

The container was modified after Citadel generated the draft. Reload the
draft, review the current runtime configuration, and confirm again.

**The Platform is unavailable**

Citadel must inspect the current runtime before changing ownership. Reconnect
the local, Agent, or Edge Agent Platform and retry.

**A runtime option blocks adoption**

Citadel cannot yet preserve that non-default option in a Deployment. Keep the
container unmanaged or first change the workload through Docker after
understanding the operational impact.

**A Compose source does not match**

Verify the Compose project name and service names. Select the source that
actually defines the running project; do not use a similar project with a
different name.

**A Compose project cannot be converted to Swarm**

Resolve every Swarm compatibility error before importing. Settings such as
`container_name`, standalone restart behavior, and unsupported namespace modes
cannot be carried into `docker stack deploy`. Portability warnings for bind
mounts, local Volumes, and fixed Host-mode ports require review on every Node.

For normal Deployment behavior, see [Deployments](/resources/deployments).

For Web Editor Stacks, see [Web Editor Stacks](/resources/stacks/web-editor).

For Git-backed Stacks, see [Git Stacks](/resources/stacks/git).
