---
title: "Git Stacks"
description: "Deploy and operate Docker Compose or Swarm Stack definitions sourced from Git."
---

Git stacks deploy Compose definitions from a Git repository as Docker Compose
projects on Standalone Platforms or native Stacks on Swarm Platforms. They
support repositories with one application and monorepos containing several
independent applications.

Configure the Git repository and any required Git credential before creating a Git stack. See [Git repositories](/resources/git-repositories).

Use deployments instead when the workload is a single Docker container and does not need Compose. See [Deployments](/resources/deployments).

Use web editor stacks instead when the Compose YAML should be stored and edited directly in Citadel. See [Web Editor Stacks](/resources/stacks/web-editor).

To import a Compose project that is already running and use a Git repository
as its authoritative source, see
[Adopt existing workloads](/guides/adopting-existing-workloads).

For encrypted dotenv files, see [Using SOPS with Stacks](/resources/stacks/sops).

## Deploy from a repository

You need a connected Platform and a repository that has synced successfully in
**Git Repositories**. Ask the application's maintainer for its Compose file path.

1. In **Git Repositories**, [connect the repository](/resources/git-repositories#connect-a-repository)
   and confirm its initial sync succeeds. For private source, configure its Git credential first.
2. Open **Stacks**, select **Add Stack**, enter a name, and choose **Git** as the source.
3. Select the Platform, repository, and branch. Leave **Pin Commit SHA** empty to track
   that branch, or enter a commit SHA for a fixed revision.
4. Select the application's Compose paths in order: base file first, then
   overrides. Select any repository environment files it requires. The
   [simple repository](#simple-repository) example below shows the minimum setup.
5. Set **Auto Update** to **Disabled** or **Notify Only** for the first deployment.
   Select **Create Stack**, then open **Bindings** and add any required variables
   and secrets. In the [Linkding example](/use-cases/git-application-deployment#the-stack-and-its-credentials),
   a single Vault binding supplies the password to both Compose services.
6. Select **Deploy**. Wait for the operation to finish and check the **Services**
   tab, application logs and application endpoint.
7. Copy the full commit SHA from **Releases** so you can return to this revision.

Pulling new Git code does not automatically deploy it unless an automatic update
policy is enabled. Start with manual deployment while you check the configuration.

Storefront loads its base Compose file before the production override.
Both Compose paths and the environment file path start at the repository root.

![Git Stack configuration showing repository, branch, ordered Compose paths, and an environment file](../../../../public/screenshots/git-stack-source.png)
![Git Stack configuration showing repository, branch, ordered Compose paths, and an environment file](../../../../public/screenshots/git-stack-source-dark.png)

## Review and deploy an update

Imagine the Stack is running commit A and a change to a watched file
lands in commit B. With **Notify Only**, B can be ready for review
while A continues to serve traffic.

```mermaid
flowchart LR
    accTitle: From a Git update to a release and rollback
    accDescr: The Stack runs A until you review B and redeploy. A successful deployment makes B current. Rolling back to the earlier healthy release pins the Stack to A.
    A[Running A] -->|Sync| Review[Review B]
    Review -->|Redeploy succeeds| B[Running B]
    B -->|Rollback| Pin[Pinned to A]
```

A [rollback](#rollback) to A pins the Stack to that commit. Review the
corrected branch before clearing the pin to resume tracking.

Use this workflow with **Disabled** or **Notify Only** update behavior and no
deploy webhook. Repository sync executes configured
[On Clone / On Pull hooks](/resources/git-repositories#clone-and-pull-hooks)
on Core; generated working-tree files are not included in Stack inputs.
It can trigger other Stacks whose automatic deployment policies are enabled.

1. Commit and push the application change to the selected branch.
2. Synchronize the repository in **Git Repositories** to refresh its cached source.
   On the Stack, select **Check for updates** to record relevant changes for that
   Stack. The check itself does not deploy or run repository hooks.
3. In **Config → Files**, select **View changes** to compare the deployed and
   latest synchronized revisions. This requires Git Repository Read access.
4. Record the deployed image digests for recovery. A Git commit can refer to
   a mutable tag that now points to a different image.
5. Review changed Compose paths, bindings, and images. Save any Stack configuration
   edits, then select **Deploy** or **Redeploy** when ready.
6. Check the operation result, service health, and application behavior. Confirm
   the deployed commit in source details after the operation succeeds.

A branch can advance between the check and deployment. To apply precisely the
revision you reviewed, enter the full 40- or 64-character hexadecimal commit ID
in **Pin Commit SHA** and save before deploying. Copy it from Git with
`git rev-parse HEAD` while the reviewed commit is checked out.
A pinned Stack does not track later branch updates until you clear **Pin Commit SHA**.
For recovery, see [Rollback](#rollback).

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

With **Watch Paths** empty, Citadel tracks the Compose paths, repository
environment files and changes under the Compose working directory when
that directory is a subfolder. A Compose file at the repository root
doesn't automatically include every other file in the repository.

Explicit watch paths replace the defaults. For example, if a root-level
`compose.yml` loads `app.json` and either file should trigger an update,
list both paths on separate lines. Citadel compares the deployed commit
with the branch head and marks the Stack outdated when relevant files change.

For an [imported Stack](/guides/adopting-existing-workloads#safe-initial-settings),
Citadel can compare the branch with the revision reviewed during import.
If that revision is missing or the Git source has changed, deploy once to
establish the comparison. Automatic deployments wait for a successful full
deployment.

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

After a sync, **Branch** shows the short commit SHA for each branch. Hover
over the SHA to see the full revision. Use **Browse** beside **Git Repository**
to inspect the selected branch or pinned commit.

Use **Discover Paths** beside **Compose Paths** or **Compose Env Files** to
find files on the selected branch. Select a file to append its path to the
matching editor. A checkmark identifies paths already in the list. Add the
base Compose file first and overrides last. You can also edit the paths
directly, one per line. Add private environment files under **Files**.

## Inspecting Deployed Source

After deployment, open **Config → Files** and select **Deployed** to browse
the revision running on the Stack. If the selected revision differs, select
**Latest** or **Pinned** to inspect it. **View changes** opens a read-only
comparison of the two commits across the repository.

Changing the repository, branch or pin in the form changes the browsing
target. The deployed revision is shown only for its original repository.
Browsing requires Git Repository Read permission.

Browsing and comparison use the local Git object database. They do not
synchronize the repository, run hooks, deploy the Stack, or change update
state. See [Git repositories](/resources/git-repositories) for content and cache limitations.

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
and has no Registry, **Check for updates** opens the **Container Registry** selector.
**Save registry and check** saves the selection and checks its service images.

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

A repository webhook requests a sync. A Stack webhook follows the Stack's
[update behavior and path filters](/guides/webhooks#git-stack-webhooks).
That guide also covers the listener URL and authentication.

For filtered branches, unsupported events and pushes with no new commit or
relevant changes, check the webhook response. To confirm a deployment, match
the delivery ID in **Stack Webhook Received** and check for **Stack Applied**
in [Activities](/guides/webhooks#activities-runs-and-alerts).

### Branch checks and retries

| Condition | What Citadel does |
| --- | --- |
| A delayed delivery matches the last successful full Apply's commit and configuration | Skips deployment. A Stack stopped since that Apply stays stopped. |
| A Generic or CI webhook omits the commit SHA | Checks the branch head. Equivalent deliveries share a pending check. A delivery during a successful lookup schedules a follow-up check. |
| The branch check finds an update to apply | Deploys the checked revision without syncing the branch again. The repository's On Pull hook runs once. |
| The Platform is offline or no Apply slot is free | Waits until the Platform is online and a slot is available. If a manual Apply finishes during a branch check, Citadel rechecks the branch. |
| A branch lookup fails | Deploys nothing and retries after a delay. After three failed checks, Citadel closes the job. |
| An Apply fails and the failure is confirmed | Retries up to twice with a delay. A successful full Apply of the same commit and configuration clears the retry. For a delivery without a SHA, Citadel uses the checked-out revision to match the failed attempt. |
| An equivalent delivery arrives during a retry delay | Keeps the scheduled retry time and attempt count, including for branch checks without a SHA. |
| A retry without a SHA finds a new revision | Checks the branch again and gives the new revision its own retry budget. After a partial Apply, even a push back to the last successful commit can redeploy it. |
| Recovery cannot confirm the outcome of an interrupted Apply | Closes the webhook job. Inspect the workload and its Activity before retrying. |

### Forgejo and Gitea

Forgejo and Gitea can use the GitHub-compatible webhook mode.

- In Citadel, enable the GitHub provider webhook and generate or enter a secret.
- In Forgejo or Gitea, use the Citadel webhook URL from the stack or repository form.
- Put the Citadel secret in the provider webhook secret field. Do not put it in the Authorization header.
- Use the push event.

Citadel accepts GitHub `X-Hub-Signature-256` signatures and the GitHub-compatible `X-Gitea-Signature` / `X-Forgejo-Signature` HMAC-SHA256 headers.

## Rollback

When a full deployment advances the Git commit, Citadel keeps the previous
healthy release in **Releases**, even if you changed nothing in **Config**.
Redeploying the same commit with unchanged settings reuses the current version.
Deploying a single service leaves the Stack's recorded revision unchanged.
A failed deployment does not qualify as a healthy rollback target.

**Rollback** applies the selected configuration and sets **Pin Commit SHA** to
the commit that release actually deployed. The Stack stays pinned, even if the
original release tracked a branch. Branch pushes won't replace the recovered
revision while you investigate.

Before rolling back, check that the earlier application version can read the
current database schema. Rollback leaves application volumes and current secret
values in place. Review image tags, bindings, and external Docker Secrets and
Configs separately.

Open **Releases** to compare the current deployment with previous healthy configurations.
**Source** shows the branch and working directory. **Commit** shows the first
12 characters of the deployed revision. Use the copy button to copy the full SHA.
On small screens, expand a row to see the source and commit.

![Storefront releases v3 and v2 from main with different commits, Preview Config and Rollback actions](../../../../public/screenshots/stack-releases.png)
![Storefront releases v3 and v2 from main with different commits, Preview Config and Rollback actions](../../../../public/screenshots/stack-releases-dark.png)

Use the eye icon (**Preview Config**) to check the Compose files, environment
files and watch paths recorded for that release.

![Release v3 preview showing main at commit 7935da45bb24, the Storefront directory and two Compose paths](../../../../public/screenshots/stack-release-source.png)
![Release v3 preview showing main at commit 7935da45bb24, the Storefront directory and two Compose paths](../../../../public/screenshots/stack-release-source-dark.png)

1. Select **Rollback** beside the release and confirm. The recorded commit must
   still be available to Citadel. If Git history was rewritten or the release
   lacks a usable commit, Citadel won't substitute the current branch head.
2. Confirm the deployed SHA in **Releases** and check service health.
   Repeat the user action that failed. For example, sign in and open a record
   created before the update. A container can be healthy while login is broken.
3. Fix or revert the change in Git. Verify the branch and review the restored
   update policy and webhook settings. The selected release may predate those
   settings. Clear **Pin Commit SHA** and save to resume branch tracking.

If a revision is missing from **Releases**, find its full SHA in Git, set
**Pin Commit SHA** in **Config**, review the current Stack settings and deploy.
This selects the source revision while keeping the current settings.

Automatic-update activity reports the commit actually applied. If the branch
advances between an update check and deployment, this can be newer than the commit
shown by the earlier check.

## Private environment files

In **Config → Files**, browse the deployed commit and the selected repository revision. When the commits differ, use the comparison to review repository changes. These views require repository access and show committed files only.

Under **Config → Files**, choose **Add environment file** or **Upload files** to supply a private env file that is intentionally absent from Git. With a working directory of `apps/api`, attach `.env` to stage `apps/api/.env`. Repository file selections are still relative to the repository root. Private project selections follow them, then explicit Bindings take precedence.

If you can edit and reveal private files, opening **Config** loads the attached
`.env` in the editor, or the first attachment if there is no `.env`. Citadel
records the private file read. Select another tab to open that file.
Read-only users with reveal permission choose which file to open.

Use **Preview Changes** to compare edits to attached environment files before
saving. Select **Stack settings** to review Git paths and other settings
changed at the same time. Files committed to Git stay in the repository comparison.

For environment files attached in Citadel, open **Activities → Stack Updated**
after saving. Each changed file has its own comparison. Select **Configuration**
to review any settings changed in that save. Viewing private changes requires
binding read and private file reveal permissions. Saved comparisons are
encrypted and retained until you remove the Stack. Use the repository
comparison above for files committed to Git.

Private file edits can survive a reload in the same tab while you stay signed in. Save before closing the tab or signing out. See [file drafts and previews](/resources/stacks/web-editor) for details.

Only private attachments support [links inside files](/guides/variables-and-secrets#bindings-in-workload-files) on a Git Stack. Check the service paths in each commit. Citadel rechecks them on Apply and leaves committed text unchanged.

Citadel stages an isolated copy of the selected commit. If Git starts tracking the same path, move or remove the private attachment before applying again. Edit committed files in Git. For a reproducible rollback, pin the commit. A tracked branch may have advanced.

When more than one Compose file defines the same file-backed Config, the last selected definition supplies the file, even for services declared in an earlier document. Keep the same source type across overrides. Combining a file with an external Config or inline content is ambiguous.

For standalone services, mount committed text files with a relative read-only bind or a file-backed Config. Use a data volume when the service needs to write. Do not combine managed file mounts with deploy hooks. See [project files](/resources/stacks/web-editor#attach-project-files) for size and staging requirements.
