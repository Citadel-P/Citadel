---
title: "Host files"
description: "Create or link a Linux Compose project, compare host edits and deploy it."
---

Choose **Host files** to keep your Compose project on a Linux Docker
Standalone host. You can continue
using SSH and Docker Compose. Linking a project leaves the files, containers,
networks and volumes in place. Host files is available in Community. Optional
Stack capabilities keep their usual license requirements.

For encrypted dotenv files, see [Using SOPS with Stacks](/resources/stacks/sops).

## Create or link a project

New rootful Linux installations and generated Platform Agent commands include
`/srv/citadel/stacks` as a writable directory. To try it, enter
`/srv/citadel/stacks/photos` and choose **Load**. The project directory can
be new. Leave the parent directory for Citadel to browse.

Administrators can load existing projects by absolute path. To delegate
access, grant **Manage Host Stack files** on the Platform and configure
[directories](#discovery-and-editing) on its executor. The user also needs
Platform Read, Stack Write, access to read Stack bindings and permission to
reveal private environment files. For new Stacks those Stack permissions
must come from roles. For a linked Stack, resource overrides also count.
Treat this grant as access to private project files throughout the configured
directories on that Platform. Deployment still requires Execute and Apply.

1. Open **Stacks → Add Stack**. Choose the Platform and
   select **Host files** under **Stack Source**.
2. Enter a directory such as `/srv/citadel/stacks/photos` or the full path to an
   existing Compose file on the Docker host. Choose **Load**.
   For a new project, use an empty directory or a new child of an existing
   directory inside a `readWrite` root. Edit `compose.yaml` and add a
   `.env` or referenced files in the editor. Nothing is written until you
   choose **Create Stack**. You can [resume an encrypted draft](#review-and-save-files)
   in the same browser tab.
   For an existing project, check the selected Compose file.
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

Creating a project validates the files and saves them on the host without
starting containers. Citadel refuses to overwrite existing files. If a
request is interrupted, check the directory and Stack list first. Some files
may already exist. Complete any missing files on the host and load the
existing project to link it.

If Citadel offers **Open existing Stack**, use that Stack. For a conflicting
project, verify the Platform, project name, running containers and resource
ownership before continuing. Multiple connections can point at the same daemon.

## Import several projects

1. Open **Stacks → Import from host** and choose a Linux Standalone Platform.
   The same permissions as linking a single project apply. The selected Core
   or Agent needs [configured directories](#discovery-and-editing). Read access
   to those directories is sufficient.
2. Filter by directory or search for a project or path. Citadel hides projects
   it already manages. Choose **Show already managed** to see those matches.
   You can't import them again. Expand a row to check the files or see why
   a project is unavailable. **Ready** imports existing containers, including
   stopped ones. **Files only** links a project without
   containers and leaves the Stack in **Created**.
3. Choose 10, 20 or 50 projects per page. Check individual projects or use
   the header checkbox to select eligible projects on the current page.
   **Select all eligible** includes matches on every page. Changing pages,
   page size or filters keeps your selections. The footer counts selections
   outside the current view. **Clear selection** and **Rescan** clear them all.

![Three projects selected for import alongside a files-only project and a project with a conflict](../../../../public/screenshots/host-import-projects.png)
![Three projects selected for import alongside a files-only project and a project with a conflict](../../../../public/screenshots/host-import-projects-dark.png)

Check the count on the import button, then choose **Import 3 Stacks** in this
example. Citadel shows progress for each project. Importing `uptime-kuma`
leaves its container stopped.

![Import progress showing immich imported, paperless importing and uptime-kuma pending](../../../../public/screenshots/host-import-progress.png)
![Import progress showing immich imported, paperless importing and uptime-kuma pending](../../../../public/screenshots/host-import-progress-dark.png)

Choose **Run in background** to close the dialog while the import continues.
Reopen it from the Stacks toolbar to see progress or results while on this
page. After navigating away or reloading, check **Stacks** and **Activities**
for completed imports.

Each import keeps the Compose project name, files and container states.
Automatic updates are disabled and drift management starts in **Detect only**.
Successful imports remain in place if another fails. **Retry failed** retries
temporary Docker errors using the original selection. If files or containers
changed, start a new scan. **Unconfirmed** means Core may still be importing
the project. Check **Stacks** and **Activities** before trying again.

Bulk import uses one conventional Compose file and its optional override in
each directory, with the default project environment. If Docker reports a
different working directory, a different list of Compose files or a one-off
container, the project shows **Conflict**. Use **Add Stack** to review the
project individually or to choose custom files, profiles or a different name.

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
host and select **Load** again.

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

The packaged default grants writes only under `/srv/citadel/stacks`.
Older installations keep their existing settings. If no directories are
configured, host files are read-only. You can deploy a readable project with
normal Stack permissions. Platform Read alone gives no access to file contents.
Only trust people who can change the project with deployment inputs.

Configure the process that runs Compose. For a Local Platform this is Core.
For Direct or Edge, configure the Agent on the Docker host. Packaged installs
need the read-only `/:/host:ro` mount. If a path is unavailable, check this
mount on the correct container and verify permissions on the host. Always
enter the actual host path in Citadel, even when the process uses a mapped path.

To customize **Browse projects**, edit the `CITADEL_STACK_HOST_ROOTS`
JSON array in the executor's environment. Keep the existing default entry
if you want to continue using it. For example, a read-only configuration is
`[{"id":"apps","hostPath":"/srv/compose","access":"read"}]`. Discovery
checks conventional filenames in each root and up to eight levels below it.
Each scan covers at most 4,096 directories, 32,768 entries and 256 matching
directories. If results are incomplete, narrow the configured roots or load
an individual file. **Browse projects** appears only when the selected
Core or Agent has discovery directories configured. Use **Check again**
after configuring directories or if the check fails. Enter the full path
if a project does not appear.

A `read` root allows discovery and linking existing projects. Creation and
file saves require `readWrite`, including for administrators. With no roots,
administrators can still link existing projects by path. Existing links
keep their normal read and deployment permissions.

To disable discovery and writes, set `CITADEL_STACK_HOST_ROOTS=[]`.
Remove the dedicated writable bind too if Core should have no write access
to this directory. Keep `/:/host:ro`.

For each additional writable directory, add a dedicated bind mount and a
matching entry. The following example retains the standard path and adds
`/srv/compose`. Put the volume entries on Core or the Platform Agent.
Keep a single roots setting in the raw environment file. Custom mounts
require [manual Core updates](/operations/upgrade-and-rollback#manual-updates).

```yaml
volumes:
  - /:/host:ro
  - /srv/citadel/stacks:/mnt/stack-roots/default:rw
  - /srv/compose:/mnt/stack-roots/apps:rw
```

```dotenv
CITADEL_STACK_HOST_ROOTS=[{"id":"default","hostPath":"/srv/citadel/stacks","executorPath":"/mnt/stack-roots/default","access":"readWrite"},{"id":"apps","hostPath":"/srv/compose","executorPath":"/mnt/stack-roots/apps","access":"readWrite"}]
```

Recreate that container with its existing data volumes. Keep `/host` read-only.
When running directly on the host, omit `executorPath` and restart the process
with the updated environment. Citadel checks that the mapping points at the
same directory and that writes preserve file ownership and mode.
If the writable mount is missing or points elsewhere, readable projects
stay read-only until you fix the mount.
For editing, the existing file must be owner-writable and its numeric owner
and group must match the process running Compose. If they differ, the file
stays read-only. You can still edit it on the host.

## Review and save files

Open **Config → Files**. Authorized readers see the original text when
opening a tab. YAML and environment files can contain credentials. Keep
downloads private. Viewing file contents requires Stack Write, permission
to read bindings and permission to reveal private environment files.
Saving requires administrator access or the Platform grant described above.

When Citadel shows **Private edits are encrypted in this tab**, you can leave
the page and return in the same tab or reload it. The blue banner confirms
the form was restored. Save before closing the tab or signing out. If edits
are only in memory, save or copy them before leaving the page.

- On a writable linked Stack, choose **Add file** to create an **Environment file**
  or **Configuration file**, or select **Upload files**. You can also create or
  upload a missing optional `.env` from its tab. Changes stay in the editor until
  you select **Save Changes**. When uploading several files, Citadel checks
  their names against Compose references, including unsaved edits.
- Use a project-relative path. The parent directory must already exist.
  Citadel creates files with owner-only access (`0600`) and never overwrites
  an existing file when adding one. Upload text files
  up to 500 KiB each and 4 MiB per batch. A Stack can track up to 64 additions.
  If Citadel cannot verify a bind path, for example because it contains
  a variable, **Add file** stays disabled.
- Added files stay in the editor even before Compose uses them. The default
  project `.env` applies automatically in **Default .env** mode. Reference
  other files in Compose, for example with a service's `env_file` or a
  top-level `configs` entry with a `file` path.
- Edit writable Compose, environment and configuration files. Label files,
  files with conflicting uses and [SOPS-encrypted files](./sops.md) stay
  read-only. Citadel never opens secret mounts or data directories in the editor.
- **Preview** compares each edited file with its current contents on disk.
  If you also changed Stack settings, select **Stack settings** to review them.
- **Save Changes** writes edited files first, then saves any Stack settings.
  Saving does not deploy. External watchers and live mounts can react immediately.
- **Discard new file** removes only that file from your draft.
- **Reset** immediately clears all unsaved file edits and Stack settings.
  Files on the host stay unchanged. If someone
  edited the same file, use **Preview** to compare and copy your edits before
  resetting, then merge them into the latest version.
- Citadel replaces each file separately. If a save is interrupted, check the
  results on disk before retrying. Citadel keeps unresolved drafts and skips
  the settings update. If only the settings update fails, retrying saves the
  remaining settings without rewriting the files.
- If a file disappears from the project, Citadel keeps its unsaved draft
  hidden in the open page. Restore its reference on the host to recover
  the draft. **Reset** discards all unsaved changes. If a read fails after
  saving, choose **Reload** to check the latest file before editing again.

Open **Activities → Stack Updated** to compare each changed file immediately
before and after that save. The count beside the tabs includes only changed
files you can view. Select **Configuration** to compare Stack settings
changed in the same save. Partial saves show which writes were confirmed
and counts for the remaining files.
Older events that recorded only counts cannot show a comparison.

Open **Stack Created**, **Stack Imported** or **Stack Applied** to inspect
the captured Compose and environment files. The editor uses the saved revision
even if someone has since changed the files on disk. Bind sources and mounted
secrets stay out of the viewer.

Comparisons can include old credentials. Citadel encrypts them with the Stack
files and removes them when you remove the Stack. Viewing them requires
Platform read access, Stack write access, permission to read bindings and
permission to reveal private environment files. Other activity readers see
counts instead of private file contents. When you change files and settings
together, open **Configuration** in the same event to see changes such as
the registry ID and Auto Update mode. **Notify only** appears as `Notify`.
If the files were saved but the settings failed, the event shows a warning.
If it says the new files were saved but could not be linked, check the
project directory and the Stack's file limit before retrying.

## Deploy and recover

While the Stack page is open and connected, Citadel checks the host about
every 10 seconds and updates the page automatically. Many open Stacks or
slow hosts can delay a check. Background checks continue after you leave.

Choose **View changes** in the **Pending host changes** banner on any Stack
tab. Select a file to compare its current text on the host with the last
successful full deployment, or with the initial files before the first
deployment. The comparison shows actual values, including credentials, to
people with file access. Live-mounted config text is excluded from deployment
comparisons. For edits saved through Citadel, use **Activities → Stack Updated**
to compare that text. Secret and data mounts have no text preview.

Under **Config → Files**, **Changed** marks files that differ on the host.
Unsaved drafts stay separate. A manual **Deploy** or **Redeploy** reviews
the current files. Save or reset local file drafts first. If the files change
during review, reload and review them again.

Changes to files alone never trigger deployment. For an imported project,
Citadel can check tagged images and detect drift before you deploy. Select
a registry and choose **Notify only** for scheduled image checks. Citadel
uses the files and services reviewed at import until a successful full
deployment establishes the deployed revision.

Automatic deployments and drift repairs require that successful deployment.
They pause if inputs differ, a check fails or ownership is unresolved.
Restore the applied inputs or deploy the reviewed changes to resume the
configured policies.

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

After a Citadel deployment, Docker can report temporary paths for the Compose
files. **Import from host** recognizes the original project when all its
containers identify the same Host selection. If older containers only record
temporary paths, choose **Review files** in the import table. **Add Stack**
fills in the project name and opens the Compose file. Check the path and
contents, then choose **Import Stack**. This leaves the running containers alone.

To remove the project's containers and eligible networks too, choose
[Delete](/resources/stacks#remove-a-stack) while the Platform is online.
Citadel checks ownership first. It keeps the Compose files, environment
files, configuration, bind-mounted data and volumes on the host.
