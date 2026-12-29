---
title: "Update applications"
description: "Review image and Git changes, deploy deliberately, and handle drift or rollback."
---

Use this workflow for applications managed by Citadel. To update Citadel itself,
follow [Upgrade and rollback](/operations/upgrade-and-rollback).

## Choose what to check

| Source | Check and apply path |
| --- | --- |
| Deployment with an external image tag | **Check for updates**, review the result, then **Redeploy**. |
| Web Editor or Host files Stack | **Check for updates** compares eligible service image tags. Review the files before deploying. |
| Git Stack | Review relevant commits and any eligible image changes for deployed services with a configured Registry. |
| Managed Swarm Service with an external tag | **Check for updates**, then **Apply**; Scale and Restart Tasks retain the applied image. |
| Citadel Build output | Run the Build, review its artifact, then deploy the consuming resource. Registry tag checks do not replace this workflow. |

Manual checks remain available with periodic updates disabled. They record update
state without deploying. **Updates available** filters on the Deployment and
Stack lists show detected changes, excluding unknown and failed checks.

## Read an image update

Citadel follows the tag you configured. In this example, the Deployment
runs Traefik **v3.8.0** and the same `traefik:3.8` tag now points to
**v3.8.3**. Select **View release** to read the publisher's notes before
you redeploy.

![Deployment banner showing the update from v3.8.0 to v3.8.3 with View release and Image details](../../../public/screenshots/deployment-image-update.png)
![Deployment banner showing the update from v3.8.0 to v3.8.3 with View release and Image details](../../../public/screenshots/deployment-image-update-dark.png)

Hover over, focus or tap **Image details** to compare **Running** and
**Available** for the target platform. Select **Full digests** to expand
the shortened values. The copy buttons always copy the full digest.
A Swarm Service can have different versions on different architectures.

![Traefik image details comparing running and available versions and digests on linux/amd64](../../../public/screenshots/image-update-details.png)
![Traefik image details comparing running and available versions and digests on linux/amd64](../../../public/screenshots/image-update-details-dark.png)

### Check individual Stack services

In the Deployments and Stacks tables, open **Update Available** in the
**Update status** column. The Stacks table shows changed services first.
Here, only `proxy` has an update. The `web` service is **Up to date**.
If more than four images changed, select **View all image updates** to
see the rest.

![Stack update card showing a Traefik update for proxy and nginx:alpine up to date for web](../../../public/screenshots/stack-image-update.png)
![Stack update card showing a Traefik update for proxy and nginx:alpine up to date for web](../../../public/screenshots/stack-image-update-dark.png)

### How Citadel identifies versions and releases

Versions come from the image publisher's metadata. A packaging suffix such as
`-ls11` can change even when the application stays the same. **Unknown** means
Citadel couldn't identify that build reliably. **Image rebuilt** means the
publisher reported the same version, source and revision, but the filesystem
layers changed. An update can also point to an older version.

For anonymous checks on recognized public registries, Core can ask GitHub for
the release matching the published repository and version. Select the repository
and tag in the card or **View release** in the banner to open it. The release
may describe the packaged image or the application.
If the release can't be verified or has no notes, Citadel omits the link.
Missing versions or release links never block an update. Opening the card uses
the saved result and sends no new requests to the registry or GitHub.

## Review and apply

1. Check the current application's health and record the applied image digest,
   Git commit, or Stack release. Keep a recoverable backup of persistent data
   before changes that can migrate it.
2. Run **Check for updates** on the saved resource. Review the result and its
   timestamp. A tag check looks for changed image content for the platforms running
   the workload; it does not select a newer version tag for you.
3. For a Git Stack, inspect changed source and watched paths. A pinned commit
   stays pinned. A manual Stack check does not update sibling Stacks; repository
   **Sync** can trigger their configured automatic-deployment policies. Repository
   [On Clone / On Pull hooks](/resources/git-repositories#clone-and-pull-hooks)
   run during synchronization when configured.
4. Save any intended configuration change, then deploy or apply. Keep the
   progress view connected and inspect the final operation result.
5. Verify current containers or Tasks, logs, and the application endpoint. Keep
   the previous artifact and data backup until the new version is verified.

Use [Git update and recovery instructions](/resources/stacks/git#review-and-deploy-an-update)
or the [Build-to-deployment workflow](/resources/builds#deploy-the-image)
for those sources. To change a fixed image version, edit its tag explicitly;
digest-pinned images do not follow a moving tag.

Pulling an image downloads it to the host. Workload checks still compare against
what each workload has applied, so its update remains available until it is deployed
through its own update policy. Changes only to other architectures or image
attestations do not trigger a workload update.

Scheduled checks show when Citadel observed the registry tag. Reusing the
same result does not advance that timestamp. Citadel checks private endpoints
such as `localhost:5000` separately on each Platform, even when they use the
same Registry. Checks for known public registries such as Docker Hub can share
results within the same Registry or between anonymous checks.

If a Registry or its credential changes during a Deployment, Stack, or managed
Swarm Service image check, Citadel discards the stale result. It checks the revision again
before starting automatic deployment. Run **Check for updates** to refresh the
result immediately.

Swarm checks use the nodes assigned to the Service's tasks. If a changed image
cannot be compared—for example, a Service has no assigned tasks or the required
registry metadata is unavailable—the check fails without automatically deploying.

## Enable automation after the manual path works

Start with **Notify Only** and attach an [alert channel](/resources/alert-rules).
Enable automatic deployment only for the resources and tags you intend to follow.
Automatic operations require the capabilities described in each resource guide.
An accepted webhook or successful Build is not proof that the application is ready.

In a Standalone Web Editor Stack, **Auto Deploy Services** redeploys only the
services with changed images. **Auto Deploy Stack** redeploys the whole Stack.
Swarm Stacks always apply the full Stack using Swarm’s rollout settings.

![Auto Update menu with Notify Only selected and the two automatic deployment options marked Team](../../../public/screenshots/stack-update-policy.png)
![Auto Update menu with Notify Only selected and the two automatic deployment options marked Team](../../../public/screenshots/stack-update-policy-dark.png)

See [Stack update behavior](/resources/stacks/web-editor#update-behavior).

## Handle drift separately

Drift means runtime state differs from the Stack's desired state. A changed image
or Git commit is an update, even when the existing runtime has no drift.

For a Docker Standalone Stack, inspect its drift report before selecting
**Reconcile drift**. Reconciliation can start stopped or resume paused containers;
extra-container removal follows the configured policy. Structural differences
require a reapply. Reconciliation requires **Operational Guardrails** and an
enabled drift policy. Consider whether a stop or pause was intentional before
repairing it. Swarm handles Task convergence separately.

## Recover an unsuccessful update

Read the failed operation and current runtime state before retrying. A Stack can
use a previously healthy release, but rollback does not restore volumes or old
secret values. Mutable image tags may also resolve differently. Git Stacks need
an explicit commit selection for exact source recovery. See
[Stack rollback](/resources/stacks/web-editor#rollback) and
[Git rollback](/resources/stacks/git#rollback).

For a Deployment, restore the intended saved configuration and previous image
reference, then redeploy. Verify application data compatibility separately;
replacing a container does not undo a database migration.

If checking fails, verify source credentials, Platform connectivity, and that a
successful deployment established the digest or commit to compare. A Stack may
retain its earlier check result after a failed check; read the error and timestamp
before treating an older result as current.
