---
title: "Host files"
description: "Link an existing Linux Compose project, compare host edits, deploy and stop managing it safely."
---

Choose **Host files** when your Compose files already live on a Linux Docker
Standalone host and you want to keep maintaining them there. You can continue
using SSH and Docker Compose. Linking a project leaves the files, containers,
networks and volumes in place. Host files is available in Community. Optional
Stack capabilities keep their usual license requirements.

## Link a project

1. As an administrator, open **Stacks → Add Stack**. Choose the Platform and
   select **Host files** under **Stack Source**.
2. Enter the absolute path on that Docker host, for example
   `/opt/apps/photos/compose.yaml`. Choose **Load Compose file**.
   You can do this for a single project without setting up discovery.
   If **Browse projects** is available, you can instead select a suggested
   Compose file. Citadel loads it immediately. Selecting an override in the
   same directory adds it to the preview.
3. Check the project name, file tabs and services. For multiple files, change
   **Advanced → Compose Settings** and load again. Enter the Compose project
   name you used on the command line if it differs from the suggested name.
   The Stack display name can be different.
4. For an unused project, choose **Create Stack**. If Citadel detects unmanaged
   running or stopped containers, the button changes to **Import Stack**.
   Choose **Import Stack**, then enter the Compose project name to confirm.
   Citadel checks the files against Docker and leaves the containers in
   their current state. If you close the dialog, the files stay loaded.
   You can also start from the unmanaged project's
   Import action. Treat paths suggested from Docker labels as hints and correct
   them if you moved the files.
5. Check **Services**. Choose **Deploy** when you're ready to start the
   project. Until the first successful deployment, Citadel compares changes
   against the files you linked. Importing creates no rollback target.

If Citadel offers **Open existing Stack**, use that Stack. For a conflicting
project, verify the Platform, project name, running containers and resource
ownership before continuing. Multiple connections can point at the same daemon.

## Match the CLI

For example, the following command describes the files and options for a
project in `/opt/apps/photos`.

```bash
cd /opt/apps/photos
docker compose -p photos --project-directory deploy \
  -f deploy/compose.yaml -f deploy/production.yaml \
  --env-file base.env --env-file production.env --profile workers config --services
```

Set **Project directory** to `/opt/apps/photos`, **Working directory** to
`deploy`, and **Project name** to `photos`. Enter the two Compose paths
relative to the project directory, one per line in that order. Select
**Project environment → Selected files** and enter `base.env` then
`production.env` on separate lines. Enter `workers` under **Profiles**.

The default working directory is the parent of the first Compose file.
If you select another working directory, it must already exist inside the
project. It can be empty.
**Default .env** uses its optional project environment file. An override file
only participates if you include it. Check the reviewed files and active
services against your CLI invocation. Your interactive shell variables do
not become Citadel deployment inputs.

In `.env` and service `env_file` files, put one assignment per line, such as
`APP_ENV=development`. Run shell commands like `echo` and `mkdir` in a terminal.
If loading fails with a filename and line number, correct that line on the
host and select **Load Compose file** again.

Keep all inputs and bind sources inside the project. For a relative mount
such as `./data:/data`, create the directory first. Citadel can load a project
under `/home`, but blocks bind mounts from that tree even when read-only.
Use a named volume or keep the project and its data under a dedicated path
such as `/srv/apps/photos`. Bind mounts also require an administrator and a
Platform policy that permits host storage.

Use static relative paths for service environment files, label files,
configs and secrets. Symlinks, protected storage, special files and oversized
inputs are rejected. Keep CLI control variables such as `DOCKER_HOST` and
`COMPOSE_FILE` out of project environment files. Use prebuilt images.
Host projects cannot use Compose `build`, `include` or `extends`.

## Discovery and editing

By default, host files are read-only. You can deploy a readable project with
normal Stack permissions. Platform Read alone gives no access to file contents.
Only trust people who can change the project with deployment inputs.

Configure the process that runs Compose. For a Local Platform this is Core.
For Direct or Edge, configure the Agent on the Docker host. Packaged installs
need the read-only `/:/host:ro` mount. If a path is unavailable, check this
mount on the correct container and verify permissions on the host. Always
enter the actual host path in Citadel, even when the process uses a mapped path.

To enable **Browse projects**, set the optional `CITADEL_STACK_HOST_ROOTS`
environment variable to a JSON array, for example
`[{"id":"apps","hostPath":"/srv/compose","access":"read"}]`. Discovery
checks conventional filenames under immediate project subdirectories when
you click **Browse projects**. The button appears only when the selected
Core or Agent has discovery directories configured. Enter the full path
if a project does not appear.

For editing in a packaged installation, add a separate writable mount of the
specific directory. The following excerpt goes on the Core or Agent service.
Merge these entries into the existing volumes and environment.

```yaml
volumes:
  - /:/host:ro
  - /srv/compose:/mnt/stack-roots/apps:rw
environment:
  CITADEL_STACK_HOST_ROOTS: '[{"id":"apps","hostPath":"/srv/compose","executorPath":"/mnt/stack-roots/apps","access":"readWrite"}]'
```

Recreate that container with its existing data volumes. Keep `/host` read-only.
When running directly on the host, omit `executorPath` and restart the process
with the updated environment. Citadel checks that the mapping points at the
same directory and that writes preserve file ownership and mode.
For editing, the existing file must be owner-writable and its numeric owner
and group must match the process running Compose. If they differ, the file
stays read-only. You can still edit it on the host.

## Review and save files

Open **Config → Files**. Authorized readers see the original text when
opening a tab. YAML and environment files can contain credentials. Keep
downloads private. Viewing file contents requires Stack Write, permission
to read bindings and permission to reveal private environment files.
Only administrators can save changes to a writable host directory.

- Edit existing Compose, project environment and service `env_file` inputs.
  Config and label inputs are read-only, even if a service also uses the
  same file as an environment file. Citadel never opens secret mounts
  or data directories in the editor. Create new files on the host.
- **Preview** compares the current draft with disk. **Reset** discards your
  unsaved edits after confirmation. Save drafts before leaving the editor.
- **Save to host** writes only changed files. **Save Changes** saves Citadel
  settings. Neither deploys the project. External watchers and live mounts
  can react to changes independently.
- If someone edits the same file, use **Compare with disk**, copy your
  changes, then **Reload** and merge them. Each file is replaced separately.
  After an interrupted save, verify saved and uncertain files on disk before
  retrying. Keep any outstanding draft until you have compared both versions.

After **Save Changes**, open **Activities → Stack Updated** to compare saved
settings such as the registry ID and Auto Update mode. **Notify only** appears
as `Notify`. This comparison excludes Host paths, file contents and hook
commands. If an event did not record the changed settings, Citadel says so.

## Deploy and recover

While the Stack page is open and connected, Citadel checks the host about
every 10 seconds and updates the page automatically. Many open Stacks or
slow hosts can delay a check. Background checks continue after you leave.

Choose **View changes** in the **Pending host changes** banner on any Stack
tab. Select a file to compare its current text on the host with the last
successful full deployment, or with the initial files before the first
deployment. The comparison shows actual values, including credentials, to
people with file access. Citadel does not keep previous text for live-mounted
configs. Secret and data mounts have no text preview.

Under **Config → Files**, **Changed** marks files that differ on the host.
Unsaved drafts stay separate. A manual **Deploy** or **Redeploy** reviews
the current files. Save or reset local file drafts first. If the files change
during review, reload and review them again.

Changes to files alone never trigger deployment. Image checks, notifications
and runtime drift detection use the applied revision. Automatic deployment
and drift repair pause while inputs differ, cannot be checked, have no
applied reference or ownership is unresolved. Resolve the warning and
restore the applied inputs or complete a successful full deployment to
resume configured policies.

For Host files, **Redeploy on success** on a build binding requests a full
Stack deployment. It uses the same checks as automatic image deployment.
Image checks require a configured registry and a tagged image in the applied
Compose files. As with Git, unresolved image variables, digest pins and
services managed through build bindings are excluded from tag checks.

Citadel reconnects previously verified containers when it recognizes their
Docker IDs on the same host and project. If an external deployment replaces
containers, **Compose containers changed** appears when Citadel cannot verify
their ownership. An administrator can choose **Review containers** in that
warning. If the Compose file also references new files, choose **Review new
inputs** in the dialog and check the file names. Confirm which containers
belong to this Stack. This updates which containers Citadel manages without
restarting them, approving new files for deployment or creating a release.

**Releases → Preview Config** opens the first changed Compose or environment
file across two deployments. Select a file tab to inspect its original text,
including comments, or **Configuration** to compare Stack settings. With one
release, the preview shows the stored snapshot. Changes made on disk after
deployment appear separately under **Pending host changes → View changes**.

File previews can contain old credentials. They require release access, platform
read access, Stack write access, permission to view bindings and permission to
reveal private environment files. Citadel records each file opened in the file
audit log. Mounted configuration files, secrets and data are outside the
release file preview.

**Releases → Rollback** deploys the stored inputs with current bindings.
Newer edits stay on disk and appear as pending changes. A rollback cannot
restore live data or the previous contents of a mutable image tag. Keep
independent backups and pin important images by digest.

## Stop managing

With Stack Delete and Platform Read permissions, choose **Stop managing**
and confirm the Compose project name. This removes Citadel settings, tag
associations, bindings and release history for the Stack.
Docker and host files stay unchanged. You can do this while the Platform is
offline once outstanding operations have been resolved. To manage the same
project again, import it as a new Stack.

To remove the project's containers and eligible networks too, choose
[Delete](/resources/stacks#remove-a-stack) while the Platform is online.
Citadel checks ownership first. It keeps the Compose files, environment
files, configuration, bind-mounted data and volumes on the host.
