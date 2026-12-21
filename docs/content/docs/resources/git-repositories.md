---
title: "Git Repositories"
description: "Connect Git repositories and credentials for Stacks and Builds."
---

Git repositories let Citadel sync source-controlled files into a local repository cache. Git stacks use that cache to deploy Docker Compose projects from branches, commits, and paths inside the repository.

For private source, select a [Git credential](/resources/credentials) when you add the repository.

Use web editor stacks instead when the Compose YAML should be stored directly in Citadel and does not need a Git workflow. See [Web Editor Stacks](/resources/stacks/web-editor).

Use Git stacks after the repository has been added and synced. See [Git Stacks](/resources/stacks/git).

Use builds when a Dockerfile in the repository should produce an image pushed to a registry. See [Builds](/resources/builds).

## Connect a repository

Ask the application's maintainer for its clone URL and branch name. For a private
repository, also prepare a read-only token or SSH deploy key.

1. Open **Providers → Git Repositories**.
2. Choose **Add Git Repository**.
3. Enter its URL and default branch and select authentication.
4. Select **Create Git Repository** and wait for the initial sync to finish.
5. Check that the repository files and branches are available before creating a Git Stack or Build Project.

Optional [On Clone / On Pull hooks](#clone-and-pull-hooks) run on Core during
synchronization. Review any configured commands before saving or synchronizing.

## Git authentication

Under **Authentication**, open the selector and choose **Use anonymous access** for a public HTTPS URL. For private source, select a credential with a matching scheme, host and port. Use **Create credential** to add one without leaving the repository form. The credential remains available even if you cancel the repository.

On an existing repository, leave **Authentication** unchanged to keep the current login. If you have read access, **View credential** opens its details in a new tab.

A credential with destination `https://git.example.com` can resolve the relative path `team/app.git`. A full URL must use the same destination. For SSH on a custom port, use a URL such as `ssh://git@git.example.com:2222/team/app.git`. Keep passwords and tokens out of URLs.

## Git Repositories

A Git repository is the source definition Citadel syncs.

Create a repository and choose:

- Name: a unique name used inside Citadel.
- Description: optional notes.
- Tags: optional filters for organizing repositories.
- Repo URL: the Git clone URL, for example `https://github.com/org/repo` or `git@github.com:org/repo.git`.
- Default Branch: the branch Citadel should sync first, such as `main`.
- Authentication can use anonymous access or a saved credential.
- Sync mode: how Citadel refreshes the local cache.
- On Pull / On Clone: optional shell commands executed on Core during synchronization.
- Webhook: optional provider webhook that queues a repository pull.

Citadel trims surrounding whitespace and trailing slashes while preserving the `.git` suffix. If your server requires that suffix and the saved URL omits it, edit the URL and sync again.

Changing a linked repository URL requires an explicit authentication choice, including for a new path on the same host. A branch change can retain the current credential.

## Sync Mode

Citadel keeps a local cache for each repository under:

```text
/app/data/repos/{repository-id}
```

Repository sync refreshes the cache and the branches available to Git Stacks.

Available sync modes:

- `Pull on interval`: Citadel checks the repository on a schedule. The pull interval is configured in minutes and must be at least `1`.
- `Manual only`: Citadel syncs when you select **Sync** or when another explicit workflow queues a repository sync.

Creating a repository or changing its default branch queues a sync of the
default branch. Changing the URL or selecting a different credential also
invalidates previously synchronized branch results. Each tracked branch must
sync successfully against the new source before scheduled Stack checks can use
it. A branch awaiting manual review after a hook failure still requires review.

A Build queued against the previous source cannot request a sync against the
replacement. Review the new source before starting another Build. Rotating
the secret in the same credential keeps the repository association intact.

Repository webhooks are separate from sync mode. A repository can be manual-only and still accept provider webhooks, or it can use interval polling and webhooks together.

Git Stacks monitor the repository's synchronized branches. Explicit Stack
checks, deployments, and Build runs can also request fresh source.

Successful background syncs (scheduled checks, webhooks, and Stack/Build cache
refreshes) do not create activity entries, even when the commit changes.
Explicit repository syncs and initial syncs requested by a user remain in the
activity history. Background failures are recorded when the error changes or
recurs after recovery; identical consecutive failures are not repeated.
The **Checks** popover shows the live check status and timestamp independently
of activity history.

## Browsing Repository Source

Open a repository and select **Browse files** from the action bar to inspect
source already available in Citadel's local cache. The toolbar identifies the
synchronized default branch and revision. Expand directories lazily and choose
a supported text file to open a read-only preview.

The browser is commit-aware. The revision displayed in the toolbar remains
fixed while you browse, even if another synchronization advances the branch.
Use **Sync** in the repository page action bar before opening the browser
when you need to retrieve the latest remote revision.

Repository Read permission grants access to committed source, including `.env`
files. Limit repository access accordingly. Citadel does not redact committed
files by name.

Browser limitations:

- files are read-only;
- binary and files above the preview limit show metadata instead of content;
- symlinks show their target but are never followed;
- submodules show their pinned commit but cannot be opened;
- Git LFS pointer files are shown as text and their referenced objects are not fetched;
- browsing never performs an automatic clone, fetch, pull, or hook;
- exact provider file links are shown only when Citadel recognizes a safe URL pattern.

An older commit may no longer be present in the cache. Citadel reports that
state instead of displaying another revision or fetching it automatically.

## Clone And Pull Hooks

Repository hooks run in the existing sync worker for manual, interval, webhook,
and Stack/Build-triggered synchronization:

- **On Clone** runs after a fresh clone, before the cache is published. A failed
  hook discards that staged clone. It runs again if the cache is rebuilt.
- **On Pull** runs after an existing checkout is refreshed, including checks
  where the commit has not changed. It does not also run after an initial clone.
- Each command runs sequentially in a separate `/bin/sh -eu -c` process. Shell
  variables and `cd` changes do not carry between commands. Required tools must
  already be installed in Core.
- **Path** defaults to `./` and must resolve to an existing directory inside the
  checkout. Absolute paths, parent traversal, and symlinks escaping the checkout
  are rejected.
- The command list has a shared 120-second execution budget. Each command allows
  at most 64 KiB stdout and 16 KiB stderr. A nonzero exit, timeout, cancellation,
  or output-limit failure stops the remaining commands and fails synchronization.

Write permission is required to change hooks; read-only users can inspect them.
Manual **Sync** requires Execute permission. While a sync is running, changes
to its source or hooks and repository deletion are rejected; metadata can still
be edited. Grant repository Write only to users
trusted to run shell commands as the Core operating-system user. Hooks are not
sandboxed; the working-directory check is not a filesystem access boundary.
Git authentication is not passed to hook processes, and temporary SSH key
files are removed before hooks start. Core's application environment is not
inherited, though the process runner supplies its normal tool environment such as
PATH and proxy settings. Command text and stdout/stderr are not included in sync
errors; the failed hook, command number, and failure reason are reported.

For repositories with hooks, failed or interrupted synchronization requires
review and a manual **Sync** of the affected branch before automatic refreshes
resume. Polling, webhooks, and deployment refreshes cannot retry that failed
branch automatically. Already completed command side effects are not rolled
back. Make commands safe to repeat, inspect external side effects before retrying,
and do not assume exactly-once execution. Disconnecting the browser does not
cancel the durable sync; Core shutdown cancels its processes.

Hook-created or modified working-tree files do not become Stack deployment inputs:
Git Stacks still materialize the selected **committed Git tree**. Commit required
inputs or generate them in CI. Stack pre-deploy/post-deploy commands remain a
separate deployment feature.

## Webhooks

Repository webhooks let a Git provider notify Citadel after a push.

Use this when you want Citadel to sync quickly after source changes instead of waiting for the next interval.

Common setup:

- Enable the webhook in the repository form.
- Select the provider and authentication format.
- Generate or enter a secret.
- Save the repository.
- Copy the listener URL into the Git provider.
- Enable the provider's push event.

Repository webhooks queue the normal repository sync path. They do not deploy a stack by themselves; Git stack deployment behavior is configured on the stack.

For webhook URL formats, authentication choices, and branch behavior, see [Webhooks](/guides/webhooks).

## Using Repositories With Git Stacks

After the repository syncs successfully, create or edit a stack and choose:

- Source: `Git`
- Repository: the synced repository
- Branch: one of the repository refs, or a branch name you enter manually
- Commit: optional, only when you want to pin the stack to one immutable commit
- Compose paths: one or more Compose files relative to the repository root
- Compose env files from repo: optional `.env` files relative to the repository root

Use **Discover compose paths** in the stack form to scan the repository branch and select Compose files. Discovery also suggests environment files alongside the Compose files. Configure working directory and watch paths separately when their defaults do not fit your project.

## Using Repositories With Builds

Builds use Git repositories as Docker image sources.

After the repository is added, create a build and choose:

- Repository: the Git repository that contains the Dockerfile.
- Branch: a discovered branch from that repository.
- Context: Docker build context path relative to the repository root.
- Dockerfile: Dockerfile path relative to the repository root.

Builds sync the selected branch before each run and store the resolved commit SHA on the run.

For build setup, see [Builds](/resources/builds).

## Common Setups

For a public HTTPS repository, choose anonymous access. For a private HTTPS repository, choose **Access token** or **Username and password** according to the provider’s requirements.

### Private SSH repository

1. Create a dedicated, read-only deploy key for the repository. Unattended sync
   does **not** support passphrase-protected private keys; leave passphrase empty.
   Store the private key only in the Citadel Git credential, using **SSH private key**.
2. Obtain the Git server's public host key and verify its fingerprint against
   provider-published fingerprints or another trusted channel. An unverified
   `ssh-keyscan` result is not trusted evidence.
3. Put that verified host-key entry in a file readable by Core. The standard
   installation uses `/app/data/git-known-hosts` (`<data root>/git-known-hosts`
   with a custom data root). For a separate read-only file, create
   `git-known-hosts` beside the installation Compose file and use this overlay:

   ```yaml
   services:
     server:
       environment:
         CITADEL_GIT_KNOWN_HOSTS_PATH: /etc/citadel/git-known-hosts
       volumes:
         - ./git-known-hosts:/etc/citadel/git-known-hosts:ro
   ```

   The source must be an existing file, not a directory. A verified entry has
   the form `git.example.com ssh-ed25519 <verified-public-host-key>`; replace the
   placeholder with the actual verified public key. For a nonstandard SSH port,
   use `[git.example.com]:2222` as the known-hosts hostname.
4. Recreate Core with the overlay, preserving its existing volumes and project
   name. Use `git@git.example.com:team/app.git`, link the matching Git credential,
   save, and select **Sync**. Confirm the sync succeeds and **Browse files**
   shows the expected committed files.

Citadel enforces strict host verification and non-interactive SSH. Never disable
host-key checking to work around a missing or mismatched entry.

## Troubleshooting

If repository sync fails:

- Confirm the repository URL can be cloned from the Citadel host.
- Confirm the default branch exists.
- For a linked credential, confirm the credential destination matches the repository URL domain.
- For HTTPS private repositories, confirm the token has read access.
- For SSH host-verification failures, check the known-hosts path, Core read access, hostname/port, and verified fingerprint; investigate changed keys before replacing them.
- For SSH authentication failures, check the deploy key, repository permissions, username and linked credential domain.
- For an unsupported-passphrase error, use a dedicated unattended deploy key without a passphrase; changing known-hosts entries does not fix credentials.
- Review the repository activity entry for the exact clone or pull error.

If a branch does not appear in a Git stack form, sync the repository first. You can still enter a branch manually when the ref has not been cached yet.
