---
title: "Git Stacks"
description: "Deploy and operate Docker Compose or Swarm Stack definitions sourced from Git."
---

Git stacks deploy Compose definitions from a Git repository as Docker Compose
projects on Standalone Platforms or native Stacks on Swarm Platforms. They
support repositories with one application and monorepos containing several
independent applications.

Configure the Git repository and any required Git account before creating a Git stack. See [Git repositories and accounts](/resources/git-repositories).

Use deployments instead when the workload is a single Docker container and does not need Compose. See [Deployments](/resources/deployments).

Use web editor stacks instead when the Compose YAML should be stored and edited directly in Citadel. See [Web Editor Stacks](/resources/stacks/web-editor).

To import a Compose project that is already running and use a Git repository
as its authoritative source, see
[Adopt existing workloads](/guides/adopting-existing-workloads).

## Deploy from a repository

You need a connected Platform and a repository that has synced successfully in
**Repositories**. Ask the application's maintainer for its Compose file path.

1. In **Repositories**, [connect the repository](/resources/git-repositories#connect-a-repository)
   and confirm its initial sync succeeds. For private source, configure its Git Account first.
2. Open **Stacks**, select **Add Stack**, enter a name, and choose **Git** as the source.
3. Select the Platform, repository, and branch. Leave **Pin Commit SHA** empty to track
   that branch, or enter a commit SHA for a fixed revision.
4. Select the application's Compose paths in order: base file first, then
   overrides. Select any repository environment files it requires. The
   [simple repository](#simple-repository) example below shows the minimum setup.
5. Review missing variables and secrets on **Bindings** and fix reported errors.
   Keep update behavior **Disabled** or **Notify Only** while validating the first deployment.
6. Select **Save**, then **Deploy**. Wait for the operation to finish and check
   the **Services** tab, application logs, and application endpoint.
7. Record the deployed commit from **Config → Source files** or the release's
   source details. This is the revision to use if you need to return to this deployment.

Pulling new Git code does not automatically deploy it unless an automatic update
policy is enabled. Start with manual deployment while you check the configuration.

Storefront loads its base Compose file before the production override.
Both Compose paths and the environment file path start at the repository root.

![Git Stack configuration showing repository, branch, ordered Compose paths, and an environment file](../../../../public/screenshots/git-stack-source.png)
![Git Stack configuration showing repository, branch, ordered Compose paths, and an environment file](../../../../public/screenshots/git-stack-source-dark.png)

## Review and deploy an update

Use this workflow with **Disabled** or **Notify Only** update behavior and no
deploy webhook. Repository sync executes configured
[On Clone / On Pull hooks](/resources/git-repositories#clone-and-pull-hooks)
on Core; generated working-tree files are not included in Stack inputs.
It can trigger other Stacks whose automatic deployment policies are enabled.

1. Commit and push the application change to the selected branch.
2. Synchronize the repository in **Repositories** to refresh its cached source.
   On the Stack, select **Check for updates** to record relevant changes for that
   Stack. The check itself does not deploy or run repository hooks.
3. In **Config → Source files**, compare the deployed and latest synchronized
   source. **Compare** and source browsing also require Git Repository Read access.
4. Review changed Compose paths, bindings, and images. Save any Stack configuration
   edits, then select **Deploy** or **Redeploy** when ready.
5. Check the operation result, service health, and application behavior. Confirm
   the deployed commit in source details after the operation succeeds.

A branch can advance between the check and deployment. To apply precisely the
revision you reviewed, set **Pin Commit SHA** to its SHA and save before deploying.
A pinned Stack does not track later branch updates until you clear **Pin Commit SHA**.
For recovery, follow [Rollback](#rollback); a saved release alone does not pin
an otherwise unpinned branch to its historical commit.

## Simple Repository

Use this setup when the repository contains one compose project.

Example layout:

```text
compose.yml
.env
```

Recommended stack configuration:

- Source: `Git`
- Repository: the linked Git repository
- Branch: select one of the synced repository refs, such as `main` or `master`
- Commit: empty, unless you want to pin this stack to one immutable commit
- Compose paths: `compose.yml`
- Compose env files from repo: `.env`, if the compose project uses it
- Working directory: empty, or `.`
- Watch paths: empty

With watch paths empty, Citadel watches the compose file, repo env files, and the inferred compose working directory. When the repository branch moves to a new commit, Citadel compares the running release commit with the branch head and marks the stack outdated only when relevant files changed.

After an update check, **Redeploy** pulses when a configured Compose file or repository environment file has changed within the watched paths. Other watched file changes and image updates highlight **Redeploy** without the pulse. Use **View changes** to review the Git diff before redeploying.

If Citadel flags a Git revision as unavailable, **View changes** stays available and scheduled Git checks skip automatic deployment for that revision.

- **Git configuration file missing** — Restore the missing Compose or environment file in Git or update its path in the Stack.
- **Unsupported Git source** — Remove committed symlinks and submodules from the entire repository tree, including paths outside the watched directories. Check the [Git source requirements](#git-source-requirements) for file count and size limits.

Run **Check for updates** after correcting the source. Watch paths control which changes trigger an update. They do not limit which files Citadel deploys.

Saving new watch paths clears the previous Git comparison and leaves image updates intact. The stack shows **Not checked** until the next Git comparison unless an image update is available. Clear **Watch Paths** to restore the default scope. Select **Check for updates** to compare the branch again without redeploying. Pinned stacks skip branch checks.

Path rules:

- Paths are relative to the repository root.
- Absolute paths are rejected.
- `..` path traversal is rejected.
- Compose paths and repo env file paths must point to files.
- For a Compose `include`, an explicit `env_file` is relative to the including project. The default `.env` belongs to the included project. For a list of included files, the first file sets their project directory unless you set `project_directory`. Keep these inputs in the staged project.
- Define deployed services and Stack-managed networks in the configured Compose paths. If an include adds a service or managed network that Citadel cannot label, Apply identifies it before starting the project. Includes can reference external networks.
- Watch paths may point to a file, a directory prefix, or a `path/**` subtree.
- Empty watch paths are usually best unless the stack depends on shared files outside its compose directory.

If the repository has already been synced, the stack form shows branch refs from the repository cache. It also shows the current deployed commit and the latest synced commit for the selected branch, so you can tell whether the stack is behind before deploying.

Use **Discover compose paths** to scan the selected repository branch and select the Compose files for this stack. Discovery suggests paths; it does not create stacks or automatically select all discovered files.

## Inspecting Deployed Source

After a Git Stack is saved, its Config tab includes **Source files**. This panel
shows:

- the linked repository and branch;
- the exact deployed commit;
- the latest synchronized commit for that branch;
- Compose and repository env files used by the deployed release.

Before the first deployment, the panel can browse the latest synchronized
revision from the saved repository and branch. Deployed source paths and
comparison become available after the first successful deployment.

Use **Browse deployed source** to inspect the immutable revision that produced
the current Stack. Use **Browse latest source** to inspect the latest locally
synchronized revision without applying it. Stack Read permission does not grant
repository source access; Git Repository Read permission is also required.

When the deployed and latest commits differ, **Compare** lists repository-wide
path changes and opens supported text files in a read-only diff. Compose and
repository env paths used by the Stack are highlighted. Added, deleted,
renamed, and copied files use the appropriate old and new paths.

The source browser remains bound to persisted source settings while the Stack
form has unsaved repository, branch, commit, Compose path, working directory,
or env-file changes. Save the Stack before browsing the updated configuration.

Browsing and comparison use the local Git object database. They do not
synchronize the repository, run hooks, deploy the Stack, or change update
state. See [Git repositories and accounts](/resources/git-repositories) for content and cache limitations.

## Git source requirements

Normal Git Stack deployment materializes the **full committed tree** on Core,
limited to **512 source entries/files and 12 MiB**. This applies to Local,
Direct Agent, and Edge execution on Standalone and Swarm Platforms. Unrelated
committed monorepo files count: Compose paths, working directory, watched paths,
and `.dockerignore` do not narrow this snapshot. `.git` internals and untracked
working-tree files are outside the committed tree.

Committed symlinks and submodules are unsupported in this Git Stack
materialization path. This is not a general restriction on repository browsing
or Build workflows. Repository sync and browsing may succeed before Stack
materialization fails. Use a smaller deployment repository when necessary;
changing only the Compose working directory does not solve a full-tree limit.

After the Git check, Core adds generated ownership content such as
`.citadel/citadel.labels.yml`. Agents check the **complete transported bundle**
against 512 files / 12 MiB again. Generated files consume that capacity: exactly
512 committed files, or source near the byte limit, may pass Core's Git check
but fail the final Agent check. Leave headroom; a repository at the numerical
maximum is not guaranteed to deploy through every connector.

## Monorepo

Use this setup when one repository contains multiple compose projects.

Example layout:

```text
stacks/
  demo-app/
    compose.yml
    .env
  caddy/
    compose.yml
shared/
  networks.yml
```

Create one Citadel stack per Compose project:

Demo App stack:

- Compose paths:
  - `stacks/demo-app/compose.yml`
  - `shared/networks.yml`, if the compose file depends on it
- Compose env files from repo:
  - `stacks/demo-app/.env`
- Working directory:
  - `stacks/demo-app`
- Watch paths:
  - empty for the default, or explicitly:
  - `stacks/demo-app/**`
  - `shared/networks.yml`

Caddy stack:

- Compose paths:
  - `stacks/caddy/compose.yml`
- Working directory:
  - `stacks/caddy`
- Watch paths:
  - empty, or `stacks/caddy/**`

This keeps unrelated monorepo commits quiet. A change under `stacks/caddy` should not mark the Demo App stack outdated unless Demo App explicitly watches that path.

For monorepos, use **Discover compose paths** after selecting the repository and branch. Citadel recognizes `.yml` and `.yaml` filenames containing `compose` separated by dots, hyphens, or underscores, such as `docker-compose.yaml`, `sample-app-compose.yaml`, `app-compose-prod.yml`, and `app.compose.yml`. Matching is case-insensitive.

Environment file discovery recognizes `.env`, `.env.production`, `demo-app.env`, and `sample-app.env.local` alongside each project's Compose files. These are suggestions; select only the files needed by the stack.

Separate folders are optional. A Citadel stack maps to one Compose project: when Demo App and Sample App have separate Compose files at the repository root, create two stacks and select the corresponding file for each.

Compose path order matters. Put the base compose file first and override files after it:

```text
stacks/demo-app/compose.yml
stacks/demo-app/compose.override.yml
```

![Git Source Paths with the Storefront working directory and watch paths for the application and shared files](../../../../public/screenshots/git-stack-watch-paths.png)
![Git Source Paths with the Storefront working directory and watch paths for the application and shared files](../../../../public/screenshots/git-stack-watch-paths-dark.png)

This demo Stack explicitly watches its application folder and `shared/**`.
Add shared paths only when changes there should mark the Stack outdated; leave
**Watch Paths** empty to use the defaults described above.

## Update Policy

For branch-tracking Git stacks, Citadel stores the exact deployed commit in the stack release source metadata. When a sync finds the same commit and the Stack has already checked it with the current configuration, its last check time can be older than the repository’s last sync. A pending update remains eligible for the next check.

- **Notify Only**: mark the stack outdated and emit an alert for relevant Git changes or service image updates.
- **Auto Deploy Stack**: automatically reapply the stack when relevant Git paths change or a service image update is detected.
- **Auto Deploy Services**: unavailable for Git Stacks. A Git commit can affect networks, volumes, env files, and dependencies.
- **Disabled**: disable periodic checks; manual checks remain available.

`Notify` and update detection remain available in Community. Automatic
deployment caused by repository or image changes requires
`Operational Guardrails` and `Automated Operations`. Deployment caused by an external webhook requires
`Automated Operations`.

Image checks run every two hours, like Deployments, using the shared registry
scanner and the Compose files at the applied Git commit. Configure a Registry on
the Stack to check tagged service images. Digest-pinned images, unresolved image
variables, and services supplied by Citadel Builds are excluded. Image-triggered
automatic updates pull images while retaining the applied Git revision; they do
not fetch the branch. Image checks ignore changes only to other architectures or
image attestations. Git synchronization remains controlled by the repository's
sync policy, including Manual mode.

A Registry is optional for Git-only updates. If a Stack is pinned to a commit
and has no Registry, **Check for updates** opens a Registry selection dialog.
**Save Registry and check** saves the selection and checks its service images.

Pinned stacks set `Commit` to a SHA. They do not track branch updates and webhook
deploys are ignored, but their tagged images can still receive updates.

Use **Check for updates** on a Git Stack to query the Git remote immediately
and compare relevant paths with the deployed commit, and inspect supported service
images immediately. Pinned stacks check only images. If no tagged service images qualify, Citadel reports **No service images checked**. The
check records update state for that Stack only; it does not apply the Stack,
run repository hooks, emit an alert, or process other Stacks that use the same
repository. It remains available when periodic update behavior is disabled.

On Docker Standalone, use **Reconcile drift** separately to compare the saved
Stack definition with running containers. Container drift reconciliation is
not available for Swarm Stacks.

On the Stacks page, use **Updates available** to show only stacks with a newer
relevant commit or detected service image update. The filter works with
search, tags, and the Platform filter.

## Build Images

Use **Build Images** when a Compose service should use an image produced by a Citadel build project.

For each service binding:

- Compose Service: exact service name from the Compose files
- Build: build project that produces the service image
- Redeploy On Build: automatically reapply that service after the selected build publishes an image

`Redeploy On Build` requires `Automated Operations`.

When the stack is applied, Citadel uses the desired artifact stored on each binding and writes a generated Compose override file. A binding without a resolved artifact falls back to the latest successful build that published an image. The override is added after the repository Compose files so the build image replaces the service image from Git without changing the repository.

You can save bindings before the first build. Each mapped project must publish an image before you apply the stack.

When a mapped build publishes an image, Citadel updates the binding's desired image reference and digest. If `Redeploy On Build` is enabled, Citadel reapplies only the mapped service. Applied state changes only after that apply succeeds.

Service-scoped deployment is supported only for Docker Standalone Stacks.
For a Swarm Stack, leave **Redeploy On Build** disabled and deploy the complete
Stack manually after the desired build image changes.

For build setup and webhook-triggered builds, see [Builds](/resources/builds).

## Webhooks

Repository webhooks trigger repository sync. Git stack webhooks trigger deploy for that stack.

Repository synchronization and pending-update detection remain Community.
Applying the stack from the webhook requires `Automated Operations`.

For the shared listener model, authentication options, URL shape, and troubleshooting, see [Webhooks](/guides/webhooks).

For Git stacks, webhook deploy still validates:

- provider authentication with the configured secret
- repository identity
- branch filter
- stack is Git-backed
- stack is not pinned
- changed paths, when the provider payload includes them

If the provider payload includes changed paths and they only touch unrelated monorepo paths, Citadel returns a no-op response without deploying or creating an activity entry.

If the payload omits changed paths, Citadel compares the branch head with the last confirmed full Apply when the saved source matches that commit. During an Apply or after an unsuccessful attempt with a different source, Citadel passes the notification to the configured update behavior. For automatic deployment, the worker checks the commit again before starting work.

Webhook activities record queued work, rejected requests, and configuration skips. Routine checks with no new commit or relevant changes, filtered branches, and unsupported events stay out of activity history; their reason remains in the webhook response. Recorded activity details include the request id, provider event, delivery id, branch, commit, repository identity, and skip reason when one exists.

Citadel ignores a delayed notification for the commit from the last successful full Apply, even if the Stack has since stopped. It can retry a confirmed Apply failure up to two times, with a delay between attempts. A successful full Apply of the same commit and configuration clears its pending retry. For Generic or CI webhooks that omit a commit SHA, Citadel matches the revision it checked out for the failed attempt. Deliveries without a SHA share a pending branch check. A delivery during a successful lookup schedules a follow-up to catch changes made while Git was responding. If the branch still points to the commit of the last successful full Apply with the same configuration, Citadel closes the check without deploying, so a Stack stopped since then stays stopped. Otherwise Citadel deploys exactly the commit it checked, without syncing the branch again, so the repository's On Pull hook runs once. If the branch check fails, for example because the remote is unreachable, Citadel deploys nothing and retries the check after a delay. Equivalent deliveries, including repeated branch checks without a SHA, keep the retry time and attempt count. After three failed checks Citadel closes the job. If recovery cannot confirm an interrupted Apply, it closes the webhook job. Check the workload and its Activity before retrying.

### Forgejo and Gitea

Forgejo and Gitea can use the GitHub-compatible webhook mode.

- In Citadel, enable the GitHub provider webhook and generate or enter a secret.
- In Forgejo or Gitea, use the Citadel webhook URL from the stack or repository form.
- Put the Citadel secret in the provider webhook secret field. Do not put it in the Authorization header.
- Use the push event.

Citadel accepts GitHub `X-Hub-Signature-256` signatures and the GitHub-compatible `X-Gitea-Signature` / `X-Forgejo-Signature` HMAC-SHA256 headers.

## Rollback

Open **Releases** to compare previous healthy configurations. Each Git release
shows its branch and a shortened commit SHA. Use the eye icon (**Preview Config**)
beside a release to check its source files before choosing **Rollback**.

![Storefront releases v3 and v2 from main with different commits, Preview Config and Rollback actions](../../../../public/screenshots/stack-releases.png)
![Storefront releases v3 and v2 from main with different commits, Preview Config and Rollback actions](../../../../public/screenshots/stack-releases-dark.png)

**Rollback** restores the saved configuration. If **Pin Commit SHA** was empty,
the branch may now point to a newer commit. To recover the exact code from v3,
check its commit in the preview and pin that revision explicitly.

![Release v3 preview showing main at commit 7935da45bb24, the Storefront directory and two Compose paths](../../../../public/screenshots/stack-release-source.png)
![Release v3 preview showing main at commit 7935da45bb24, the Storefront directory and two Compose paths](../../../../public/screenshots/stack-release-source-dark.png)

1. Hover over the short commit in the release details to see the full SHA.
   Match it to the commit in your repository and copy the full SHA.
2. In **Config**, set **Pin Commit SHA** to that SHA. Review the repository,
   Compose paths, environment files, and bindings, then save.
3. Select **Deploy** or **Redeploy**. The commit must still be available to Citadel.
4. Verify service health and confirm the deployed commit in **Source files**.

Keep the commit pinned while diagnosing the regression. Clear it and save only
when you intend to resume branch tracking and the configured update policy.

Rollback does not restore application volumes or historical secret values.
Review bindings, image references, and external Docker Secrets or Configs
before deploying an older revision.

Automatic-update activity reports the commit actually applied. If the branch
advances between an update check and deployment, this can be newer than the commit
shown by the earlier check.

## Private environment files

In **Config → Files**, browse the deployed commit and the selected repository revision. When the commits differ, use the comparison to review repository changes. These views require repository access and show committed files only.

Under **Config → Files**, choose **Add environment file** or **Upload files** to supply a private env file that is intentionally absent from Git. With a working directory of `apps/api`, attach `.env` to stage `apps/api/.env`. Repository file selections are still relative to the repository root. Private project selections follow them, then explicit Bindings take precedence.

Private file edits can survive a reload in the same tab while you stay signed in. Save before closing the tab or signing out. See [file drafts and previews](/resources/stacks/web-editor) for details.

Only private attachments support [links inside files](/guides/variables-and-secrets#bindings-in-workload-files) on a Git Stack. Check the service paths in each commit. Citadel rechecks them on Apply and leaves committed text unchanged.

Citadel stages an isolated copy of the selected commit. If Git starts tracking the same path, move or remove the private attachment before applying again. Edit committed files in Git. For a reproducible rollback, pin the commit. A tracked branch may have advanced.

When more than one Compose file defines the same file-backed Config, the last selected definition supplies the file, even for services declared in an earlier document. Keep the same source type across overrides. Combining a file with an external Config or inline content is ambiguous.

For standalone services, mount committed text files with a relative read-only bind or a file-backed Config. Use a data volume when the service needs to write. Do not combine managed file mounts with deploy hooks. See [project files](/resources/stacks/web-editor#attach-project-files) for size and staging requirements.
