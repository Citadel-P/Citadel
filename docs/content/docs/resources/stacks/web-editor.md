---
title: "Web Editor Stacks"
description: "Author and operate Stack Compose files directly in the Citadel editor."
---

Web Editor Stacks deploy Compose YAML stored in Citadel as a Docker Compose
project on a Standalone Platform or a native Stack on a Swarm Platform. Use
this when the application does not need a Git repository workflow.

Use deployments instead when the workload is a single Docker container and does not need Compose. See [Deployments](/resources/deployments).

Use Git stacks instead when the Compose files should be reviewed, versioned, and deployed from a repository. See [Git Stacks](/resources/stacks/git).

To import a Docker Compose project that is already running without applying it
again during onboarding, see [Adopt existing workloads](/guides/adopting-existing-workloads).

For encrypted dotenv files, see [Using SOPS with Stacks](/resources/stacks/sops).

## Deploy a Compose file

1. Open **Stacks** and select **Add Stack**.
2. Choose a name, an online Platform, **Web Editor** as the source, and a Registry such as **Docker Hub**.
3. Paste the application's Compose file and fix any reported errors.
4. Select **Create Stack**. On the saved Stack's **Bindings** tab, add any referenced variables and secrets. See the [Doppler](/guides/doppler) and [Vault / OpenBao](/guides/vault) examples.
5. Select **Deploy**. Check the result on the **Services** tab.

Unsaved settings and Compose content are restored after a reload in the same
browser and account. Use secret bindings such as
`${WORDPRESS_DB_PASSWORD}`
instead of embedding credentials. Compose content containing literal credentials
is excluded from the browser draft; required secret references and MariaDB/MySQL
random-root-password flags can be restored.

Try [your first Stack](/getting-started/first-stack) if you do not have a Compose file yet.
On Swarm, Citadel checks whether the Compose fields can be represented by native Swarm services.

Remove any Compose `pre_start` init containers before applying the Stack.
Citadel rejects them in every policy mode because it cannot assess their
separate container permissions.

## Compose example

This example publishes a web service on port `8080` and keeps its content in a
named volume:

```yaml
services:
  app:
    image: nginx:alpine
    ports:
      - "8080:80"
    volumes:
      - app_data:/usr/share/nginx/html

volumes:
  app_data:
```

Saving changes does not update the running application. Select **Deploy** or
**Redeploy** in the header to apply them. Use [volume browsing](/resources/docker/volumes#browse-and-download-files)
to inspect the named volume's contents.

If the first deployment fails, **Redeploy** keeps pulsing after you save a correction. The reminder pauses while the Platform is offline or [bindings need review](/guides/variables-and-secrets#after-changing-a-binding). Deploy the whole Stack successfully to clear the reminder. Updating just one service can leave other services on an earlier configuration.

After the first successful full deployment, **Redeploy** pulses when the saved Compose definition or attached files differ from the applied configuration. Applying or reverting those changes clears the reminder, unless a partial rollout left services using different file revisions.

## Files

The Compose editor stores one Compose YAML document in Citadel. It is the source of truth for a web editor stack.

Use Docker Compose syntax for Standalone Platforms. Swarm Stacks use Docker's
supported Compose v3 fields; Citadel checks compatibility before deployment.

- `services` define the containers Citadel deploys.
- `volumes` define named Docker volumes.
- `networks` define stack-specific or external networks.
- image tags should be explicit when you want predictable updates, for example `postgres:16` instead of `postgres:latest`.

Citadel injects ownership labels during apply. Do not manually define labels reserved by Citadel.

## Attach project files

Follow [Advanced Stack configuration](/guides/advanced-stack-configuration) to build a working Nginx example and verify changes after redeployment.

In **Config → Files**, paste the example below into `compose.yml`. It sets the Caddy image tag from a private file and the application mode from a Stack binding.

```yaml
services:
  web:
    image: caddy:${TAG}
    env_file: [./env/web.env]
    environment:
      APP_MODE: ${APP_MODE}
    volumes:
      - ./Caddyfile:/etc/caddy/Caddyfile:ro
```

1. In **Bindings**, add the variable `APP_MODE` with the value `production`.
2. In **Files**, choose **Add file → Environment file**. Create `.env` with `TAG=2-alpine` and turn on **Compose interpolation**.
3. Add `env/web.env` with `APP_MODE=development`. Leave **Compose interpolation** off. The service reads this file through `env_file`, but its explicit `environment` setting takes precedence.
4. Choose **Add file → Configuration file** and add `Caddyfile` with your server configuration. You can also use **Upload files** for existing files.
5. Return to `compose.yml` and check **Variable references**. Save the Stack, then deploy.

![Compose editor showing TAG from .env on line 3 and APP_MODE from a Citadel variable on line 6](../../../../public/screenshots/compose-references.png)
![Compose editor showing TAG from .env on line 3 and APP_MODE from a Citadel variable on line 6](../../../../public/screenshots/compose-references-dark.png)

The service runs `caddy:2-alpine` with `APP_MODE=production`. Only `env/web.env` is passed to the container through `env_file`.

In a private env file, open **Variable references** and select **Link variable** or **Link secret**. Choose **Link all** to [link all eligible names in this file](/guides/variables-and-secrets#environment-and-configuration-files). To link a secret, leave **Compose interpolation** off and reference the file through the intended service’s `env_file`. Configuration files accept variable links only.

If several files supply the same Compose variable, the last selected file wins. Explicit Bindings take precedence over all selected files.

If you see **Missing** or **Checked on deploy**, [check the source of each name](/guides/variables-and-secrets#compose-references).

Select an attached file and use **File actions** to change its position, rename it or remove it. Update any affected Compose references before saving. Citadel leaves ordinary data directory mounts alone.

The editor stays read-only while Citadel loads the initial Stack files. A dot beside a filename indicates unsaved changes. When editing a Stack, choose **Preview** to compare files and Stack settings together. If another editor saves while you work, Citadel keeps your edits open and disables **Save Changes**. Copy your edits before choosing **Reset**, then reapply them to the latest version.

Before saving, choose **Preview Changes** to compare each edited file with its
saved version. For example, editing Compose, `.env` and Auto Update gives you
three tabs. Select **compose.yml**, **.env** or **Stack settings**.
Comparing private files requires **Reveal private env files**. Citadel records
access to the saved revision. The settings comparison excludes file contents.

After saving, open **Activities → Stack Updated** to compare the previous
and saved versions of each changed file. This works before deployment.
Select **Configuration** if the same save also changed Stack settings.
Changes to private environment files appear only if you can read bindings
and reveal private files. Comparisons are encrypted, can contain old
credentials, and are removed with the Stack. Older activities may have only
the configuration snapshot.

Reloading the same tab while signed in restores your draft, including edits to `.env` files. Once you edit a private file, Citadel keeps the Stack draft in that tab so edits in another tab cannot replace it. Citadel encrypts private file contents in the tab’s draft.

Wait for the encrypted draft confirmation before reloading. Citadel keeps the draft while saving. If saving fails, you can retry without re-entering the files. Wait for a successful save before closing the tab or signing out. If the editor reports that edits are only in memory, save or download the files before leaving. Encrypted drafts require HTTPS or localhost and available browser storage.

If **File contents needed** appears, open the affected file. Choose **Restore saved version** to use the last saved file at that path and keep your other edits. For a new file, paste the contents again or remove the file. **Discard draft** removes all unsaved changes to this Stack.

Use text files up to 500 KiB each, 64 files and 4 MiB total. Keep `.git` and `.citadel` paths free. Private files cannot be combined with deploy hooks, Compose builds, includes, extensions via `extends` or `label_file`. Use prebuilt images. For writable data, use a volume.

Standalone Docker needs API 1.45 or newer, Compose with volume subpath support, and a local image for staging. Each mounted revision uses a separate volume. Give each file its own absolute destination. After Compose resolves variables, the destination must point below the container root and contain no `..` components. For example, mount two files at `/app/config/app.conf` and `/app/config/extra.conf`. Mounting the first file at `/app/config` would prevent Docker from creating the second path. Keep older volumes for rollback. Rolling back can restore old credentials from an attached env file. Bindings resolve again when the release runs.

If you import an existing project, finish the import before attaching files. On Swarm, only Configs referenced by services need their linked variables at Apply.

**File changes pending** means the saved files changed or services may be running different revisions. If you apply a file change to one service and then undo the edit, that service still has the changed file. Even an Apply of the entire Stack can fail after updating only some services. In that case the notice stays visible after you undo the file changes. A validation rejection before rollout leaves the running files unchanged. Apply the whole Stack successfully to bring every service back in sync.

If copying or verifying a configuration file was interrupted, retry Apply. Citadel can clean up an unfinished copy or an abandoned verification container when the same Core or Agent still has its local staging record and the writer has stopped. If Citadel cannot verify the volume, it leaves it in place. Check which containers use the volume before attempting any manual cleanup.

Select a file tab to open it in the editor. Anyone with Stack read access can read configuration files. Private env filenames are visible to users with Stack binding read access. Without **Reveal private env files**, readers see a disabled tab. Writers with Stack binding write access can still select **Replace contents** to supply new text without reading the saved version.

Citadel encrypts private env files in storage. Opening or downloading saved private text requires **Reveal private env files**. Citadel records these actions without the file contents. A service that receives an environment variable can still read its value.

Docker output can include values from private env files, so Citadel hides that
output during Apply. For recognized failures, the progress sheet and Activity
show a short explanation. For example, if a published port is in use, change
the host port in `ports` from `8085:80` to an available mapping such as
`8086:80`, save and redeploy. If Docker leaves a container in `Created` after
the failed start, the Stack stays **Failed** until it starts or you retry.
Unrecognized errors stay generic.

## Variables And Secrets

Use **Bindings** for values you want to manage individually or reuse across workloads.

Compose file:

```yaml
services:
  app:
    image: ghcr.io/example/app:${IMAGE_TAG}
    environment:
      APP_ENV: ${APP_ENV}
      API_KEY: ${API_KEY}
```

Then define `IMAGE_TAG`, `APP_ENV`, and `API_KEY` on the stack `Bindings` tab.

Citadel checks required references against the selected project files and Bindings at deploy time. It writes the resolved Bindings to a generated env file for Docker Compose interpolation.

Generated env file path:

- Leave empty for the default temporary path.
- Set it only when the Compose project or scripts need a predictable env file path.
- The path is relative to the Docker Compose run directory.

For more detail, see [Variables and secrets](/guides/variables-and-secrets).

## Update Behavior

On Docker Standalone and Swarm, Web Editor Stacks can check service image tags
for new digests when a registry is selected.

Select a **Container Registry** before enabling notifications or automatic updates. It is
optional when updates are disabled and your images can be deployed without
Registry credentials.

- `Disabled`: disable periodic checks; manual checks remain available.
- `Notify Only`: record image update availability and emit an alert.
- `Auto Deploy Services`: pull updated images and redeploy only changed services. Available for Docker Standalone only.
- `Auto Deploy Stack`: pull updated images and redeploy the full stack.

For registry setup, see [Container Registries](/resources/registries).

Image update checks only work for services with image references that can be resolved as repository and tag pairs. Pinned digest-only images are not checked as tag updates.

Use `Notify Only` for production stacks until the stack has been tested. Use auto-deploy modes only when the image tag policy is controlled and rollback expectations are clear.

Update detection and `Notify Only` remain available in Community. Automatic
deployment caused by a detected image change requires Team's
`Operational Guardrails` and `Automated Operations` capabilities.

Use **Check for updates** on the Stack page to query the selected registry
immediately. The check records service-image update state but does not pull or
apply an image, emit an alert, or run an automatic deployment. It remains
available when periodic update behavior is disabled.

If no Registry is configured, the check opens the **Container Registry** selector. Choose
**Save registry and check** to save it in the Stack configuration and run the
check. If the check fails, the Registry stays saved and you can retry.

Citadel compares registry image content against the deployed image, so the first
check can detect an update. On Standalone, it uses the platforms of the Stack’s
container images; on Swarm, it uses the nodes assigned to its Service tasks.
Changes only to other architectures or image attestations are ignored.
If the deployed digest is unavailable, deploy the Stack with registry access
before checking again. Services whose images come from Citadel Builds are
excluded because their artifact state is managed by the Build workflow.

On the Stacks page, use **Updates available** to show only stacks with a
detected image update. The filter works with search, tags, and the
Platform filter.

## Build Images

Use **Build Images** when one or more Compose services should use images produced by Citadel build projects.

For each service binding:

- Compose Service: exact service name from the Compose file
- Build: build project that produces the service image
- Redeploy On Build: automatically reapply that service after the selected build publishes an image

`Redeploy On Build` requires Team's `Automated Operations` capability. Without
it, Citadel records the desired artifact and waits for a manual stack apply.

When the stack is applied, Citadel uses the desired artifact stored on each binding and injects that image into the generated Compose content. A binding without a resolved artifact falls back to the latest successful build that published an image. You can save bindings before the first build. Each mapped project must publish an image before you apply the stack.

When a mapped build publishes an image, Citadel updates the binding's desired image reference and digest. If `Redeploy On Build` is enabled, Citadel reapplies only the mapped service. Applied state changes only after that apply succeeds.

Service-scoped deployment is supported only for Docker Standalone Stacks.
For a Swarm Stack, leave **Redeploy On Build** disabled and deploy the complete
Stack manually after the desired build image changes.

For build setup and webhook-triggered builds, see [Builds](/resources/builds).

## Project Name

Docker Compose uses a project name to group containers, networks, and volumes.

By default, Citadel derives the Compose project name from the stack name. Set **Project Name** only when:

- importing or taking over an existing Compose project
- keeping the runtime project name stable while renaming the Citadel stack
- avoiding a collision with another Compose project on the same platform

Use the dedicated Compose import flow for an existing running project. It
preserves the detected project name, compares the supplied Compose source with
the running services, and associates the project without running Docker
Compose.

Project names must start with a lowercase letter or digit and contain only lowercase letters, digits, dashes, or underscores.

## Pre Deploy And Post Deploy

Use advanced commands when the stack needs host-side work around `docker compose up`.

Pre-deploy and post-deploy commands are available only for Docker Standalone
Stacks. They are hidden and rejected for Swarm Stacks.

Pre deploy examples:

- log in to a private registry
- generate a config file
- create a host directory for a bind mount

Post deploy examples:

- run a migration command
- seed initial data
- notify another system

The command path is relative to the run directory. Keep commands idempotent; they may run again during a reapply or rollback.

## Network changes during deployment

When a project-managed network changes, Citadel makes Compose recreate the selected services attached to it so their DNS names and aliases keep working. **Redeploy the full Stack** when several services share the changed network. Docker can block network replacement if another service is still connected.

The first redeploy after upgrading may also recreate these containers to record their network settings. Expect a brief interruption. Store persistent data in named volumes or bind mounts because replacing a container discards its writable layer.

## Destroy Before Deploy

**Destroy** is available only for Docker Standalone Stacks. It stops and
removes the Compose containers before redeploying the Stack, causing downtime.
Enable it only when the application requires a full shutdown. Leave it disabled
when you can update the project in place. Service-scoped auto-deploy does not
use **Destroy**.

**Destroy** retains the project networks. Citadel labels the default network
and other project-managed networks so you can retry a failed replacement or
delete the Stack after its last container has gone. When a network’s
`external` setting uses an environment variable, the rendered value determines
ownership. External networks remain under their existing owner.

## Verify project identity after an import or failed Apply

After a Stack has deployed or imported a Docker project, its project name and Platform are fixed. Use **Rename** to change the display name. To deploy under a different project identity, create a separate Stack. The same check applies to scoped Apply and rollback. An imported Stack can have a different display name from its Docker project. If the first Apply creates containers, Swarm services or networks and then fails during startup, convergence or a post-deploy command, Citadel keeps the original project identity for retry and Delete.

On upgrade, Citadel can recover an older import's missing project name from a single committed reservation on the same Platform. A Git webhook queued against the old configuration may need a fresh delivery after repair. If the recorded names conflict, verify the original project in Docker Resources before editing the Stack.

Citadel records the Docker IDs of imported containers and Swarm services. After a manager outage, an imported service must still match its recorded ID and Docker namespace for Apply or Delete. A stopped Compose container can verify its network through the configured network ID. A reimported workload with a former Stack label must match the recorded Docker ID, and the former Stack must still be absent.

## Troubleshoot an unverified network

If an empty network blocks a retry because Citadel cannot verify ownership,
open **Platform → Docker Resources → Networks**. Verify the network ID,
Compose labels and attachments against the original Stack. A project name
alone is insufficient to identify its owner.

- To retry Apply, have an administrator remove the network after confirming
  that it belongs to the project and is unused.
- To delete the Stack, leave the empty local Compose network in place.
  Citadel skips it during deletion. Review it separately under
  [Networks](/resources/docker/networks).

## Drift Management

Drift management compares the Compose definition against containers currently running on the platform.

This feature applies to Docker Standalone Stacks. Swarm owns Task convergence
and does not expose these container drift controls.

- `Disabled`: do not check runtime drift.
- `Detect only`: detect drift, alert, and optionally mark the stack degraded.
- `Auto-fix safe drift`: allow safe fixes such as starting stopped containers or resuming paused containers.

Use drift detection when operators may change containers outside Citadel and you want Citadel to report those differences.

A successful Compose deployment can finish before Docker health checks pass. If a service fails its health check, open **Services** to review container health and logs. For connection errors, check that the service and its dependency share a network and that the dependency's service name resolves there.

Manual drift checks remain available in Community. Continuous drift monitoring
and automatic safe reconciliation require Team's `Operational Guardrails`
capability.

The manual **Reconcile drift** action also requires Operational Guardrails and
an enabled drift policy. Inspect the report first: an intentionally stopped
container should not be restarted merely to clear a warning. See
[handling drift](/guides/application-updates#handle-drift-separately).

## Rollback

Rollback uses a previously healthy release snapshot. For web editor stacks, the rollback snapshot includes the Compose content and stack settings from that release.

When you edit a stopped Stack, **Start** runs its existing containers. Use
**Redeploy** to apply your edits. The previous working configuration stays
available for rollback, even if you saved several drafts before redeploying.
Rollback applies the selected snapshot and replaces the current editor contents.

Rollback does not restore application volumes or historical secret values.
Bindings are resolved again, and mutable image tags can point to newer images.
Review those dependencies before rollback. Swarm Secret and Config limitations
are described in the [Swarm guide](/resources/stacks/swarm#create-and-deploy-a-swarm-stack).

## When To Use Web Editor Stacks

Use web editor stacks for:

- small internal services
- quick Compose deployments
- stacks managed by Citadel administrators
- environments where Git integration is not available

Use Git stacks for:

- production GitOps workflows
- pull-request review before deployment
- monorepos
- webhook-triggered deploys from a Git provider
- pinning deployments to specific commits
