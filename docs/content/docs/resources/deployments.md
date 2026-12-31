---
title: "Deployments"
description: "Create and operate Citadel Deployments for single-container workloads."
---

Deployments let Citadel run and manage a single Docker container on a selected platform. Use a deployment when one image is enough and you do not need a multi-service Docker Compose project.

Use a stack instead when the workload needs multiple services, Compose networks, Compose volumes, or Git-backed Compose configuration.

To bring an existing standalone Docker container under Citadel management
without recreating it first, see
[Adopt existing workloads](/guides/adopting-existing-workloads).

## Health

The **Health** icon appears in the Deployments table, in the **Container** tab,
and before **Backup** in the main tabs.
Hover or select it for a summary; **View details** opens the current container's
health history and diagnostics. History requires access to the Platform, and
probe details use the existing Inspect permission.

Health updates automatically from container observations. It is separate from
whether the container is running, image updates, and deployment operations.
Missing or stale observations show **Unknown**, never a passing check. A stopped
Deployment is **Not running**; a missing container is called out in the summary.
An observed exit alone does not mean the Deployment was intentionally stopped.
Citadel uses recorded stop requests to distinguish intentional inactivity from
unexpected exits; restarting the container supersedes the previous stop intent.

Use the **Health** filter to find failures or missing coverage. Hiding **Health** in
**Columns** also hides and pauses its filter, preserving your selection.

## Run one container

You need an online Docker Standalone Platform and an image name.

1. Open **Deployments**, select **Add Deployment**, and choose a name and Platform. Start the name with a letter or digit.
2. Choose **External** and a **Container Registry**, then enter the image and tag.
3. Select at least one existing **Network**, then add the application's required ports and persistent storage.
4. Select **Create Deployment**, then **Deploy**. Wait for the operation to finish.
5. Open the Deployment to check its container and logs.

After creation, the Deployment header shows the Platform and its status. Select
the Platform name to open it if you have access. You can’t change the Platform
of an existing Deployment.

Expand the header to see the container image, uptime, restart count, and
**Published ports**. Hover over or select a port to see how host ports map
to container ports and protocols. The header uses Docker’s reported bindings.
Changes in Config appear here only after Docker publishes them.
Select the image name to inspect it when Docker has reported its image ID
and you have access to the Platform.
Uptime starts at the current container’s most recent start. Restarts count
Docker restarts of that container and reset when it is replaced. Both show a
dash when Citadel has no recent observation of a running container.

For a complete example, follow [your first Deployment](/getting-started/first-deployment).
The sections below explain the other settings. Saving alone does not update the running container.

If you used **Stop** in Citadel, **Redeploy** applies your changes and leaves the
replacement stopped. Docker shows the new container as **Created** until you
select **Start**. An unexpected exit alone does not count as a stop request.

After a rename, select **Redeploy** to replace the container. Citadel first checks
the name on the target Docker daemon. If another container already owns it, even
a stopped one, Citadel leaves the linked container in place. Choose a free name
and redeploy.

## Security

The progress sheet shows advisory policy findings separately from the deployment
result. If an enforced protection blocks the operation, the sheet shows the failure.

The protection shield shows effective settings for this Deployment. See [workload overrides](/resources/platforms/security#workload-overrides).

Open **Config → Advanced → Security** to set protections for a Deployment on Docker Standalone.

| Setting | What to select |
| --- | --- |
| **Cgroup namespace** | Select **Private** when a finding says the container shares its cgroup namespace with the host. A private namespace limits which Linux control groups the container can see. |
| **Prevent privilege escalation** | Select **Enabled** when a finding says no-new-privileges is off. This prevents a process from gaining privileges by executing another program. |

**Docker default** uses the host's default for the setting. If the Platform enforces a protection, the form shows the effective value and marks it **Required by platform**.

Save and select **Redeploy** to recreate the container with the new settings. When either protection applies, Citadel checks that the target Docker daemon runs Linux before removing the existing container. **Start** and **Restart** reuse the existing container. After redeploy, the next successful runtime check updates **Policy findings**. To verify the settings immediately, open **Container → Inspect** and check `HostConfig.CgroupnsMode` and `HostConfig.SecurityOpt`.

## Image Source

External images are pulled from a registry during deploy.

Use this for normal deployments:

- Registry: the configured Citadel registry to pull from
- Image reference: the image and tag, for example `nginx:1.27` or `ghcr.io/example/api:1.4.2`

For registry setup, see [Container Registries](/resources/registries).

Local images are selected from images that already exist on the target Docker host.

Use local images when:

- the image was built directly on the platform
- the image is loaded by another process
- the platform cannot pull the image from a registry

Build images are produced by Citadel build projects.

Use this when the deployment should run images produced by a build:

- Image Source: `Build`
- Build: the build project that produces the image
- Redeploy On Build: automatically redeploy this deployment after the selected build publishes an image

`Redeploy On Build` requires Team's `Automated Operations` capability. Without
it, a published image advances the desired artifact, but an operator must
deploy it manually.

You can save the deployment before the first build. The form shows the latest, desired, and applied images. Enable **Push to registry** on the Build Project and publish an image before deploying.

Citadel deploys the stored desired artifact and pins it to its digest when available. If the deployment has no saved artifact, Citadel uses the most recent image the project published.

For build setup and webhook-triggered builds, see [Builds](/resources/builds).

Auto update is only available for external image sources. It is disabled for local images and for external images pinned by digest, such as `nginx@sha256:...`.

Build images use `Redeploy On Build` instead of registry auto update.

## Networks

Select the Docker networks the container should join. The networks must already exist on the target platform.

To create one first, follow [Networks](/resources/docker/networks).

Use the same network for containers that need to communicate with each other. Use a public or proxy network when a reverse proxy needs to reach the deployment.

If Redeploy reports **“This Deployment shares the host network”**, open **Config → Networks**, remove `host`, and select a bridge network. If clients reach the application through a host port, keep that port reachable with a [port mapping](#ports). Save and select **Redeploy**. Redeploy uses the saved network selection.

The progress log can also say that Docker will choose the cgroup namespace and that Citadel will leave no-new-privileges unchanged. These are informational notices. The policy finding count excludes them. To check the replacement's actual cgroup namespace, open **Container → Inspect** and look for `HostConfig.CgroupnsMode`.

## Ports

For an external image, enter one mapping per line in **Ports**. The first number is the host port
and the second is the container port.

```text
8080:80/tcp
5353:53/udp
```

If a host port is already in use, open **Config → Networks → Ports** and change
the first number to a free port, for example from `8085:80` to `8086:80`.
Save and select **Redeploy**. The container still listens on port `80`.
Docker can leave the failed container in `Created` with its name reserved. If the first start failed, **Redeploy** keeps pulsing after you save the corrected port mapping.
Redeploy replaces the container linked to this Deployment using the saved port mapping.

A container port alone, such as `80/tcp`, does not publish a host port.
The Deployment editor does not support a host IP prefix. To bind a port to
`127.0.0.1`, use a [Compose Stack](/getting-started/first-stack).

For local images, Citadel can detect exposed image ports and pre-fill mappings. Review the mappings before deploying; exposed image metadata does not always match the ports you want public on the host.

Only publish ports that must be reachable outside Docker networks. For internal service-to-service traffic, prefer Docker networks without host port publishing.

## Volumes

Volumes mount persistent storage or host paths into the container.

Examples:

```text
app_data:/data
/srv/app/config:/etc/app:ro
```

Use Docker named volumes for application data you want Citadel to track for backup policies.

See [Volumes](/resources/docker/volumes) to create storage or browse its contents.

Deployment storage policies include explicitly named volume sources and supported bind mounts discovered from the synchronized container, such as `/srv/app/config:/etc/app`. Host-path backups require Platform write access.

## Environment

Enter one variable per line. Use a literal like `LOG_LEVEL=info` for non-sensitive values. Store passwords and tokens in **Bindings** and reference them by name.

**Variable references** shows each referenced variable or secret. Select a line number to jump to its use. If a name is marked **Missing**, correct the reference or define the binding before deploying.

Choose **Load .env** to [load assignments into the editor](/guides/variables-and-secrets#load-an-environment-file), or paste them directly. Literal values stay in the configuration. Loading and saving leave existing bindings unchanged.

In this example, `API_URL` uses the global variable `API_HOST`. You can save now and add the missing `LOG_LEVEL` binding before deploying.

![Environment editor with three literal assignments, a global API_HOST variable and a missing LOG_LEVEL binding](../../../public/screenshots/deployment-env-import.png)
![Environment editor with three literal assignments, a global API_HOST variable and a missing LOG_LEVEL binding](../../../public/screenshots/deployment-env-import-dark.png)

Use the same name on both sides or map a binding to a different container variable.

```text
LOG_LEVEL=${LOG_LEVEL}
DATABASE_PASSWORD=${POSTGRES_PASSWORD}
PUBLIC_URL=https://${API_HOST}
```

Define referenced values on the deployment `Bindings` tab or as global bindings. At deploy time, Citadel resolves only the referenced keys, injects them into the container environment, and redacts secret values from logs and activity output.

For more detail, see [Variables and secrets](/guides/variables-and-secrets).

### Encrypted environment file (SOPS)

Use one age-encrypted dotenv file up to 512 KiB per Deployment. If you need a test file or a key, follow the [SOPS guide](/guides/sops).

1. In **Config → Environment**, choose **Load .env** and select the encrypted file. It opens in a read-only tab with a **SOPS** badge. Switch to **Environment** to edit ordinary variables. Save the Deployment.
2. Open **Bindings → Add Binding → Encrypted environment file (SOPS)**. Choose an [age credential](/resources/credentials#import-an-age-credential-for-sops) that can open the file. Check the number of verified keys and select **Add binding**.
3. Deploy or redeploy. Core decrypts the file and passes every entry directly to the container. Leave those names out of the Environment editor. A duplicate name blocks deployment.

Values from this file are literal. You do not need to reference them with `${NAME}` or add individual bindings. They are unavailable to configuration file templates. Anyone with access to the Docker daemon or the process environment can still read them.

Replacing the file disconnects the credential. Connect it again before deploying. After rotating the key, test access and save the updated binding. Removing the binding leaves the encrypted file in place and blocks deployment until you reconnect or remove the file. Saving a change leaves the running container alone.

After saving, open the file tab to review the original encrypted text and binding status. The preview is read-only and works before you connect an age credential. It shows any comments or fields left unencrypted in the original file. Preview, replacement and removal require a personal account with Deployment Write, Resource Bindings and Platform Read. Keep a copy of the file because browser drafts exclude it.

Duplicating a Deployment omits both the file and its binding, even when copying volume data. Upload the file and connect an age credential on the copy before deploying. Citadel cannot reconstruct the encrypted file by adopting a container previously deployed with SOPS.

## Configuration Files

Under **Config → Configuration Files**, choose **Add configuration file** to name a file and paste its contents, or **Upload files** to import existing text files. Select **Edit file location** beside the filename to change the relative filename or the absolute container destination, such as `/etc/app/settings.toml`. Avoid overlapping a volume or another file. Anyone who can read the Deployment can read this configuration.

When adopting a container, finish adoption before adding files or loading a new environment file. A configuration file needs its own destination. For example, a file at `/app/config` conflicts with a volume at `/app/config/cache`, including an anonymous volume. A sibling such as `/app/config-cache` is fine.

To use an existing `API_HOST` variable in `settings.toml`, enter `host = "${API_HOST}"`. Expand **Variable references** below the editor and select **Link variable**. The green highlight confirms the [variable link](/guides/variables-and-secrets#environment-and-configuration-files).

![settings.toml mounted at /etc/app/settings.toml with API_HOST linked to a global variable on line 2](../../../public/screenshots/deployment-config-file.png)
![settings.toml mounted at /etc/app/settings.toml with API_HOST linked to a global variable on line 2](../../../public/screenshots/deployment-config-file-dark.png)

Config files cannot link secrets. A full redeploy uses current variable values and mounts a new volume if the rendered text changes.

Save the desired version, then redeploy. **Redeployment required** stays visible when the saved files differ from the last successful deployment, including when you remove a file. If another user changes the Deployment while you edit, copy your edits before discarding the draft and reviewing the new version. Docker mounts the file read-only from a revision-specific volume. The daemon needs API 1.45 or newer and permission to use the volume. Keep previous volumes while any container still uses them.

## Auto Update

Auto update checks external image tags for changed content on the Deployment’s
platform. Changes only to other architectures or image attestations are ignored.

- `Disabled`: disable periodic checks; manual checks remain available.
- `Notify Only`: record update availability and emit an alert.
- `Auto Deploy`: pull the updated image and redeploy the container automatically.

`Notify Only` remains available in Community. `Auto Deploy` requires Team's
`Operational Guardrails` capability.

Citadel checks periodically. When an image update is found:

- Notify mode marks the deployment as having an update available.
- Auto Deploy mode recreates the container with the updated image.
- Failures emit deployment auto-deploy failure alerts when alert rules are configured.

Use **Check for updates** on a deployed external image to query its registry
immediately. This manual check records whether an image update is available but
does not pull, redeploy, or alert. It remains available when periodic update
behavior is disabled.

For an [adopted container](/guides/adopting-existing-workloads#safe-initial-settings),
select **External** and the original tag in a registry you can read. Citadel
can verify the linked image and check for updates before its first redeploy.
Automatic deployment waits for that redeploy.

After deployment, Citadel compares the registry image with the recorded digest.
Saving a port or environment change keeps that digest. If you change the
registry, image name, or tag, deploy the new image before checking for updates.

On the Deployments page, use **Updates available** to show only deployments
with a detected image update. This filter works with search, tags, and the
Platform filter. Deployments that have not been checked or whose last check
failed are not shown as having an available update.

Use `Notify Only` for production deployments until the image tag and rollback process are proven. Use explicit version tags for predictable updates.

Follow [Update applications](/guides/application-updates) for the complete
check, deploy, verify, and recovery workflow.

## Resources

Resource profiles set CPU and memory limits for the container.

- `Automatic`: leave resource allocation to Docker.
- `X-Small`: 0.25 CPU, 256 MB RAM.
- `Small`: 0.5 CPU, 512 MB RAM.
- `Medium`: 0.5 CPU, 1 GB RAM.
- `Large`: 1 CPU, 2 GB RAM.
- `X-Large`: 2 CPU, 4 GB RAM.

Choose a limit when a workload should not be able to consume the host unexpectedly. Leave automatic for simple or trusted workloads where Docker defaults are acceptable.

## Lifecycle

Lifecycle controls container restart and shutdown behavior.

Restart policy:

- `No`: do not restart the container automatically.
- `Always`: restart whenever the container stops.
- `Unless Stopped`: restart unless a user manually stopped it.
- `On Failure`: restart only when the container exits with a non-zero code.

Stop signal:

- `SIGTERM`: default graceful shutdown signal.
- `SIGINT`: interrupt-style graceful shutdown.
- `SIGKILL`: force stop immediately.

Stop timeout is the number of seconds Docker waits for shutdown before forcefully terminating the container.

For services, `Unless Stopped` or `Always` is usually appropriate. For one-off or diagnostic containers, use `No`.

## Command And Labels

Command overrides the image default command.

Example:

```text
--config=/etc/app/config.yml
--log-level=info
```

Use labels for user-defined Docker metadata:

```text
com.example.owner=platform
com.example.service=api
```

Do not use labels reserved by Citadel.

## Deploy, Redeploy, And State Actions

Use **Deploy** for the first apply of a created deployment.

Docker uses the Deployment name for the container. If Docker reports that another container already uses the name, choose an unused name and select **Redeploy**. Renaming saves the new name without changing any running container. The previous failure stays visible until another operation replaces it.

Use **Redeploy** to recreate the container from the saved image, ports,
mounts and other settings. Saving alone leaves the existing container
in place.

```mermaid
flowchart LR
    accTitle: Saved changes and the container serving traffic
    accDescr: With container A running, saving a change leaves it pending. A successful redeploy creates B. If a secret lookup fails before replacement, A continues to run.
    Old[Container A] -->|Save changes| Pending[Pending changes]
    Pending -->|Redeploy succeeds| New[Container B]
    Pending -->|Secret read fails| Same[A still running]
```

For example, if a [secret lookup](/guides/variables-and-secrets#scope-and-overrides)
fails before Docker replaces container A, **Activities** can show a failed
redeploy while **Health** still describes A. Check the current container
after a failure. A later failure during replacement can leave a different
runtime state.

When you save a change that needs a new container, the save notification reminds you to redeploy. **Redeploy** pulses in the header until you apply or revert the change. The reminder pauses while the Platform is offline or [bindings need review](/guides/variables-and-secrets#after-changing-a-binding). An available image update also highlights **Redeploy**.

Runtime actions:

- **Start** starts a stopped deployment.
- **Stop** stops a healthy deployment.
- **Pause** pauses a running deployment.
- **Resume** resumes a paused deployment.
- **Delete** removes the deployment and its managed runtime container.

If a platform is disconnected, deploy and runtime actions can fail because Citadel cannot reach the Docker host.

## Duplicate

The **Duplicate** menu is available on the detail page, in each list row's action
menu, and in the bottom action bar when one Deployment is selected. It offers
**Configuration only** and **Configuration + data**. Configuration only opens a
prefilled add form from the saved configuration. Configuration + data opens the
copy wizard on the source Deployment's page; unavailable data copies show a reason.

The duplicate flow:

1. opens the normal add form
2. copies editable configuration into a draft
3. shows warnings for platform-specific values such as host bind mounts
4. lets you edit the draft and select **Review & create** to check shared resources
5. saves the new Deployment when you select **Create copy**

The new Deployment stays undeployed. Automatic updates and build-triggered
redeployment are disabled; configure these on the new Deployment after reviewing
its targets. The source Deployment is unchanged.

**Configuration only** copies settings, **not data**. Named volumes, bind paths,
networks, ports and binding references can still point to the original storage
or external systems. Review these before Apply.

Runtime state, container IDs, history, generated credentials, resolved secret
values and access grants are not copied.

Deployment-scoped variables and secret references are copied when you save the duplicate. Global bindings continue to be inherited. You need permission to view and manage resource bindings to copy them.

**Configuration + data** uses a three-step wizard to name the copy, choose
current data or existing backups, and review the new storage. Copying current
data does not require a backup policy; confirm source consistency first. It restores
into fresh volumes before creating an undeployed Deployment. Existing backups in a
reachable S3-compatible repository can be restored on another Standalone Platform;
current-data copies stay on the source Platform. Bind mounts and anonymous mappings must be handled separately;
see [Copy a workload with data](/resources/backups#copy-a-workload-with-data)
for requirements and recovery.

## Adopt An Existing Container

Use **Adopt as Deployment** from an unmanaged standalone container to create a
Deployment without restarting or recreating the current container. Citadel
opens the normal add form with a configuration draft and keeps the source
Platform fixed.

Adoption does not deploy anything. A later Redeploy can recreate the container
from the reviewed definition. Containers that belong to Docker Compose must be
imported as complete Stacks instead.

See [Adopt existing workloads](/guides/adopting-existing-workloads) for eligibility, secret
handling, unsupported runtime settings, and first Redeploy guidance.

## Backups

Deployment backup policies cover explicitly named volume sources in the saved
configuration, such as `app-data:/app/data`, and supported bind mounts discovered
from the synchronized container on standalone Docker.

The backup icon (a database) at the far right of the main tab bar is available from every
tab. Hover, focus, or click it to see coverage for each volume and bind mount,
including the most recent successful backup when available.
Use **Configure backup** to open a prefilled policy form, or follow an existing
policy link to manage its schedule, retention, repository, and runs centrally.

Runtime-only anonymous volumes, such as those created from an image's `VOLUME`
instruction or a destination-only mount, are not included in deployment policies.
The card marks them **Not included in deployment backups**. Use the individual
volume's **Configure backup** link to create a separate Docker volume policy using
its generated name. That policy targets the exact volume, so it does not follow
a replacement anonymous volume after container recreation.

Supported bind mounts discovered from the synchronized deployment container
are included alongside declared named volumes. Review host paths in the source
preview. The policy creator and run-as identity need Platform write access for
host data. A direct **Host file or directory** policy can also protect a single
path. Tmpfs, nested mounts, system/runtime paths, and writable layers remain excluded.
The protected count covers listed storage targets, not all application state.

For backup setup and restore behavior, see [Backups](/resources/backups).

Use the **Backup** filter to find resources by coverage status. Open the **Backup**
icon for policy details. See [Backup coverage](/resources/backups#coverage-on-resource-pages)
for status meanings; a successful manual backup alone does not mean scheduled
protection is active.

## Diagnose a Failed Deployment

During **Deploy** or **Redeploy**, the sheet follows **Image → Configure → Deploy → Save**.
Citadel prepares the image, resolves configuration, applies the container changes
and saves the result. Policy warnings remain visible throughout the operation.
When the operation finishes, the result appears above the stages.
**Technical logs** opens automatically on failure when details are available.
If you closed the sheet, select the attempt in [Operations](/resources#follow-an-operation).
Open **History → Operations** on the Deployment to inspect the failed attempt.
In **History → Activities**, select the failed **Deployment Applied** event.
The event details show the recorded configuration and failure message.

An image pull can take several minutes without a new progress message. Citadel
sends keepalive data during quiet periods to keep the progress connection active;
these do not appear as log entries. Closing the sheet or losing the browser
connection does not cancel an accepted deployment. If the connection fails,
check the Deployment's status and **Activities** before retrying.

![Deployment Applied activity details showing the configured image and a manifest unknown failure for a missing image tag](../../../public/screenshots/deployment-failure-details.png)

This demo failure refers to `nginx:demo-missing`. Compare the image reference in
**Attempted configuration** with the failure message, correct the image tag under
**Config**, save, and deploy again. Check the status of **Deployment Applied**
to confirm whether it succeeded.

On a successful deployment, open **Snapshot** for the recorded configuration.
When Citadel recorded a previous deployment, choose **Changes** for the diff.
Use the tabs to inspect sections such as environment, storage and networking.
The **Config files** tab shows file metadata.

Container logs describe the application's output after a container starts. A
failure while pulling an image can occur before there is a container to inspect.

The **Container** tab remains available when a Deployment is degraded or stopped.
Use the **Container view** selector to switch between **Logs**, **Inspect**,
**Terminal**, and **Stats**. Logs and inspection are available while the container
exists and the Platform is reachable. Each live tool requires its own permission.
**Terminal** also requires a running container and no Deployment operation in progress.

Expand **Processes** below the Inspect data to view the container's running
processes. This section requires Platform Read and Inspect permission and uses
the same cached snapshots and live updates as the [container Processes view](/resources/docker/containers#processes).

If the Platform is offline, live tools are unavailable. Previously loaded
container details are marked as last known; retained statistics and **Activities**
can still help explain the failure. Deleted containers may no longer have logs or
inspection data. A Deployment that has never created a container shows **Not
deployed** instead.

## When To Use Deployments

Use deployments for:

- one-container services
- utility containers
- simple reverse-proxy targets
- workloads that do not need Docker Compose

Use stacks for:

- multiple containers deployed together
- shared Compose networks and volumes
- Compose overrides or advanced Compose syntax
- Git-backed deployment workflows
