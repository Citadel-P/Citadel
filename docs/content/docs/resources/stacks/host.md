---
title: "Host files"
description: "Manage a Linux Compose project in place, review external edits and deploy approved changes."
---

Use **Host files** to link existing Compose files, reserve the project name and
monitor changes on a Linux Standalone Platform. Linking leaves files, containers,
networks and volumes unchanged. This source is available in Community.

Choose **Stacks → Add Stack** when the project has no Docker resources.
Running or stopped containers, project networks or volumes and an existing
reservation block an empty link. For a project already running in Docker,
choose **Import Stack → Host files** on the unmanaged Compose project. See the
[adoption guide](/guides/adopting-existing-workloads) for other source types.

## Load a Compose file

As an administrator, open Citadel locally or over HTTPS. In **Stacks → Add
Stack**, choose a Linux Standalone platform, give the Stack a name and
select **Host files**.

1. Enter the absolute path on the Docker host, for example
   `/home/alex/docker/photos/compose.yaml`, and select **Load Compose file**.
   The folder containing the file becomes the project directory. You can
   keep other projects elsewhere. No environment change or restart is required.
2. Check the project name and services. Use the file tabs to inspect the
   original Compose YAML and overrides in order. **Expand editor** gives
   you more space. The preview is read-only. Values written directly in
   YAML are visible, including any inline credentials.

   Select a local Compose config such as `app.json` to see its contents.
   For `.env`, service environment files and label files, select **Reveal**.
   **Hide** or switching tabs clears the displayed values. The editor shows
   the original text, including any credentials. Docker secrets stay hidden.

   **Data mounts** lists the
   paths and access requested by the project. **Unavailable** means Citadel
   could not verify a mount. Check its path, type and permissions.
   The default `.env` is optional unless a service requires it through
   `env_file`. A file used for both roles appears once. Add missing required
   files on the host or correct their paths and load again.
3. For overrides, profiles, a different Compose project name or a specific
   environment file, go to **Advanced → Compose Settings**. List additional
   Compose files relative to the project directory, in CLI order. Load again
   after changes.
4. Choose a registry or published builds if needed. Check the access shown
   for each mount. File configs and secrets require read-only access.
   Below the preview, select **Allow mounts and review** to confirm the
   listed access for this Stack. For a project without mounts, select
   **Review selection**. Changing the registry or builds requires a new review.
5. Select **Link Stack** when ready. If the Stack name is taken, change
   **Name** and try again. Your review stays valid. If the project already
   has containers, use **Import Stack** and review the existing members.
   Load again if your sign-in credential changes, you edit a project file
   or an optional file appears or disappears before linking. Each load
   clears mount approval and resets membership to Strict.

Your browser saves the **Compose file on host** path in the Stack draft.
The path stays saved if the platform goes offline or discovery times out.
If Citadel denies file access, it clears the saved path and keeps the
other draft settings.
Preview contents stay in memory. Citadel encrypts saved YAML and environment
values when linking. Earlier versions can contain old passwords.
After a reload, re-enter any advanced Compose settings, then load the file
and review the selection again. Choose **Discard draft** to remove the
saved path and other draft settings.

Host deployments require manual review. **Auto Update** and **Destroy**
stay off. Citadel monitors the selected files separately from runtime
**Drift Management**, which stays disabled. **Pre Deploy** and **Post
Deploy** commands are unavailable for Host files.

A new private project gets its own read-only source mapping. Projects under
an installation mapping keep that mapping and its configured access.
Loading a path does not share the parent directory or grant deployment
rights. **Stop managing** removes the private mapping and leaves the
files and workloads in place.

## Enable a source root

To let authorized users browse multiple projects, set
`CITADEL_STACK_HOST_ROOTS` in the environment file of the service that
reads the files. Use Core’s `.env` for Local or the Agent’s environment
file on the Docker host for Direct and Edge. Skip this step to
[load one project](#load-a-compose-file) as an administrator.

For example, to share `/home/alex/docker/photos/compose.yaml` and other
projects inside `/home/alex/docker`, add this line with your own parent path.

```text
CITADEL_STACK_HOST_ROOTS=[{"id":"apps","hostPath":"/home/alex/docker"}]
```

With the supplied Docker Compose installation, keep the read-only
`/:/host:ro` mount and [apply the change](/getting-started/configuration#apply-a-setting-change).
For a service running directly on the host, restart it with the updated
environment. In **Add Stack → Host files**, select **Browse shared directories**
if offered, choose **apps**, then **Find projects** and **photos**.
The picker shows the ID you chose. It keeps the absolute path private.

The default is read-only. You can list up to 32 distinct IDs with
non-overlapping directories in the same JSON array. Choose a short ID such
as `apps`. Citadel reserves IDs consisting of `project-` followed by exactly
32 hexadecimal digits for private projects. Configure any
[editing access](#edit-a-selected-file) or shared data grants before linking.
Deployment requires separate approval. Removing an entry stops discovery
and can interrupt monitoring of linked Stacks. It leaves files and workloads
in place.

Use absolute paths to dedicated directories. Whole homes, system trees such
as `/etc`, `/var`, `/root` and `/run`, hidden directories, symbolic links,
bind aliases and Docker storage are rejected. The executor must be able to
traverse each parent and read the selected files. A separate filesystem at
`/home` or `/mnt/storage` can hold projects when its mount is verifiable.
For example, you can configure `/mnt/storage/compose`. A project cannot
cross another mount inside the configured directory. A missing or invalid
mapping blocks discovery until you fix the configuration.

For a read-only directory,
Citadel resolves the path automatically. An explicit `executorPath` still
selects a specific mapping. Writable directories require it.
Core supports a Unix socket opened by Docker or passed to it by systemd.
Core checks the daemon ID, Docker data root and the process that answers
the versioned Docker information request before and after each read. If Add Stack reports a verification error,
check that Core connects directly to Docker, shares its mount namespace and
can inspect its executable and namespace under `/proc`. The running executable
must match `dockerd` installed in a `bin` or `sbin` directory under `/`,
`/usr` or `/usr/local`. After resolving a temporary problem, select
**Retry Host discovery** in Add Stack. Review the selection again before
linking.

Discovery uses an empty private directory to check the installed Compose
version. A missing or unsupported plugin still allows files-only discovery
and linking. Install the supported version on the selected executor to
enable import and model-based actions. A read-only filesystem prevents
editing even when the configuration requests write access.

The tested rootless setup runs native Core and Docker in the same RootlessKit
mount namespace. It supports source reads, a first deployment and a no-op
with preloaded images. Access to a socket in another namespace is insufficient.

For a containerized executor keep the existing `/host` mount read-only.
For example, Citadel checks `/srv/compose` through `/host/srv/compose`. The process
must be able to verify its own running container, the local socket, the
daemon and the effective mount flags. A directory with the right name
alone cannot establish that mapping. The executor reads the host mount
table through `/host/proc/1/mountinfo` to detect mount changes hidden by
a private bind. If the table is inaccessible, discovery fails.

A restart clears pending reviews and suspends access until Citadel checks
the project again. The same executor image can reattach the same backing
storage after restart. A different executor image, Docker data root, host
mount, directory identity, projection or access mode requires mapping review.
Revoke existing decisions and review the new mapping before reapproving it.
Review the IDs separately if a whole project changed while disconnected.
Direct and Edge Agents check the path on their own host and must connect over TLS.
Build-only and Swarm-node Agents cannot act on Host sources.

## Connect to Core

With a human account and discovery permission, you can see directory IDs,
access modes, Compose availability and setup instructions over direct HTTP.
Loading a path, browsing projects, reading files, linking and deploying
require HTTPS or a local connection. Source permissions are separate from regular Stack access.

- **Local Core** — Open Citadel on `localhost` or `127.0.0.1` using the
  configured public HTTP port. If you set `CITADEL_HTTP_ALLOWED_HOSTS`,
  include the address you use.
- **Local Core in Docker** — Publish the Core port on loopback only, for
  example `127.0.0.1:18000:8000`. Set `CITADEL_PUBLIC_URL=http://localhost:18000`
  and open that URL. Use your actual published port. Core checks its own
  Docker port bindings and bridge gateway using the local socket and the
  read-only `/host` mount. A port published on all interfaces doesn't qualify.
- **Remote access** — Use HTTPS directly to Core or configure a
  [trusted HTTPS proxy](/operations/tls-and-secure-agent-transport#recommended-reverse-proxy).
  For [Nginx on the host](/operations/reverse-proxy-nginx-host), Docker may
  show Core the bridge gateway as the immediate proxy. Configure the address
  Core actually sees. Forwarded HTTP doesn't count as local access.

| Action | Required access |
| --- | --- |
| Load a Compose file by absolute path | Administrator with discovery and management rights |
| Discover or preview shared projects | Platform Read with HostStackSources and type-wide Stack Create |
| Link or import | Discovery rights and Platform Write with ManageHostStackSources |
| Compare | Stack Read and Platform Read with HostStackSources |
| Change selection or review IDs | Compare rights, Stack Write and Platform Write with ManageHostStackSources |
| Open linked documents, configs and private inputs | Compare rights, Stack Write, ReadStackBindings and RevealPrivateEnvFiles |
| Save one document | Reveal and change selection rights on a writable mapping |
| Enable or revoke a decision | Administrator with management rights |
| Deploy | Compare rights, ApplyStack, DeployHostStack, reviewed approval and resource access |
| Roll back | Deployment rights, RollbackStack and ViewStackReleases |
| Stop managing | Stack Delete and Platform Write with ManageHostStackSources |

## Link files

To link from a shared directory, select **Host files** in Add Stack.
You can still choose Web Editor or Git while Host files is unavailable.
Linking requires permission and an eligible directory. Stack readers can
see the source status. **Review changes** and **Stop managing** each require the corresponding
Platform grant from the table above.

1. Open **Stacks → Add Stack**, select a Linux Standalone Platform and name the Stack.
2. Select **Browse shared directories** if offered, choose a directory if needed and click **Find projects**. Choose a project or type its immediate directory name. Discovery stops after 100 candidates or the scan limit. Nested files require an explicit path.
3. Enter the exact Compose project name. This is the name you would pass to `docker compose -p`. Enter one project-relative YAML path per line, in the order you would pass `-f`. Include overrides explicitly.
4. Choose the working directory and profiles. Leave the directory blank for the first Compose file's parent or enter `.` for the project root. **Default** tracks the working directory's `.env`, including absence. **Selected files** tracks the listed files in order. **None** skips project environment files. Service `env_file` inputs are tracked separately.
5. Click **Review selection**. Administrators can inspect the YAML and referenced files
   in the file tabs after review. Shared directory discovery alone does not
   grant access to file contents. Click **Link Stack** when ready. Changing
   the selection, editing a file or changing the credential requires a fresh review.

For example, `photos/deploy/compose.yaml` and `photos/overrides/prod.yaml`
share the project directory `photos`. Enter `deploy/compose.yaml` followed
by `overrides/prod.yaml`. The default base is `deploy`. A service file
reference to `../app.env` resolves inside `photos`. If you normally run
`docker compose --project-directory .` from `photos`, enter `.` instead.
Both files then resolve `./app.env` and `./data` from `photos` and the default
environment file is `photos/.env`.

The reader supports simple services, static local environment and label
files, ordinary named and anonymous volumes, and the bind subset below.
Builds, includes, hooks, external providers, custom volume drivers and
unsupported fields block review. Eligible projects can use approved local
files for configs and secrets. Citadel checks their metadata and mount
destinations. Only a referenced, project-relative `configs` file with
read-only access can open in its own tab. If containers already mount
the file, each must mount that exact file read-only. Citadel hides the
contents if a container mounts the parent directory or the project also
declares the file as a secret.

Preview supports UTF-8 text up to 2 MiB per dependency. A binary or
oversized config leaves the other tabs and link review available.
Before linking, use `.env`, `.env.production` or
`production.env` style names for project environment previews. Other
explicit project environment files can be opened after linking.

### Reproduce a file review

From the project directory, an explicit environment selection looks like this.

```sh
COMPOSE_DISABLE_ENV_FILE=1 docker compose -p photos \
  --env-file env/first.env --env-file env/last.env \
  -f deploy/compose.yaml -f overrides/prod.yaml config --quiet
```

When you choose **Selected files**, enter the directory where you run
Compose relative to the project root. For example, from `ops` the argument
`--env-file ../env/first.env` selects `env/first.env`. Check the paths
shown before confirming. Citadel saves these project-relative paths once.
The working directory and Compose file selectors remain relative to the
project root. On a new link Citadel can suggest the last literal top-level
`name` or the Compose base directory. Choosing a suggestion requires a
fresh review. For a name that uses interpolation, enter the resolved
project name yourself.

Later project environment files take precedence. Service `env_file` paths and
relative binds use the Compose base. With Compose 5.6.1 a later entry for
the same service and literal env path replaces its earlier required flag.
Another service can still require the file. Citadel accepts the Compose
5.6.1 warning about an obsolete top-level `version` field. Resolve any
other warnings before continuing.

Service environment and label files must be independent of the executor.
For example, an ordinary `TOOL_PATH=${PATH}` depends on the executor's
search path and blocks review. Use a fixed value, escape a literal dollar
with `$$`, or use `format: raw` on a service environment file whose values
must remain literal. If an ordinary declaration also reads the same file,
the ordinary checks still apply.

Expand **Verify with Compose** in the comparison to
see the command for your selection when the storage checks allow it.
The command checks the host files. Start with a clean shell. Exported
variables can change the result, and the command omits Citadel binding
values, registry credentials and image overrides. Never substitute a
temporary path from a container label for the selected project directory.

Citadel retains the selected YAML and supported text inputs, including
literal passwords in environment files, encrypted in the database. Keep
the encryption key with your recovery materials. Back up application data
separately. A source comparison cannot restore a database or volume.

## Keep application data separate

For `/srv/compose/photos/compose.yaml` the following entries work with an
existing directory and an existing regular file.

```yaml
services:
  web:
    image: nginx
    volumes:
      - ./data:/data
      - ./config.yml:/app/config.yml:ro
```

When you load a single file by path, review and allow both existing
objects in the preview. The approval covers only the exact relative paths,
object types and access modes in this Stack. It cannot authorize a different
mount added to the YAML later. If an installation already maps the parent
directory, its grants apply.

For projects linked through the shared picker, reserve both paths on the
executor at installation. Replace the earlier example with this configuration
before linking.

```sh
export CITADEL_STACK_HOST_ROOTS='[{
  "id":"apps", "hostPath":"/srv/compose",
  "dataSources":[
    {"projectDirectory":"photos","path":"data","kind":"directory","access":"readWrite"},
    {"projectDirectory":"photos","path":"config.yml","kind":"file","access":"read"}
  ]
}]'
```

The same relative grants work under a dedicated home subdirectory such as
`/home/alex/docker`. A grant for `photos/data` covers only that exact bind
source for the Host project. Ordinary workloads retain their home directory
restrictions.

Each data entry names an exact project-relative object. Its access setting
limits the mode a Compose declaration may request. Data mount checks inspect
metadata only. A bind mount alone never grants a file preview. Citadel
does not browse application data directories. Keep every application data path reserved even when it is
temporarily absent from your YAML. Reserve data before selecting a project.

You can reorder entries and change another project's reservations without
interrupting this link. Changing this project's reservations, even unused
ones, or changing the root's location, identity or access blocks comparison.
Restore the approved configuration to resume checks.

For links created with an earlier whole-root check, run **Review changes**
once with the original configuration and entry order before editing the
list. This preserves the linked snapshot and scopes future checks to the
project.

Compose resolves relative sources in every file from the first file's parent
or your explicit working directory. With `deploy/compose.yaml` use `../data`
for a sibling directory at the project root. Default writable, explicit
`:rw`, `:ro` and simple long-form binds are supported for file review.
For an absolute application data source, reserve the exact host path in
`dataSources`. Use a separate directory under
`/srv/citadel-data/<root ID>/<project directory>/`, for example
`/srv/citadel-data/apps/photos/archive`. Give the grant its own kind and
access. This directory is never a source root. The packaged executor
checks the data through its read-only host mount.

If a separate disk is mounted directly at `/srv/citadel-data`, set
`storageIdentity` on each absolute grant to the result of
`stat -c '%d:%i' /srv/citadel-data` on the host. A missing disk or changed
device or inode blocks that mapping. Without this setting the data must
be on the same filesystem as `/srv`. Other submounts, missing objects,
symlinks, hard-linked files and overlaps with selected inputs block review.
When you load a file and again when you review it, Citadel checks the
project directory, any shared Compose root and the parent directories of
each mounted file or directory. They must be owned by root or the account
running Core or the Agent. Only the owner may have write access. An
application can still write *inside* its approved data directory.

For example, if `./app.conf` supplies the Compose config `app_config`,
`/app_config` is the default target inside the container. Check the directory
containing `app.conf` on the host. For a dedicated project you own, if
`ls -ld ~/docker/photos` shows group write access and you don't need it,
run `chmod g-w ~/docker/photos` and load the file again. Leave the contents
and the application data directory alone. Citadel never provisions the
source or changes its permissions.

Host deployment refuses images that declare
`VOLUME`, even when the Compose file maps a named volume to the same
destination. Citadel cannot verify how Compose will reuse or create each
image volume. Unexplained anonymous and inherited mounts also block deployment.

The reader uses the trusted Compose plugin under
`/usr/libexec/docker/cli-plugins/` or `/usr/local/libexec/docker/cli-plugins/`
to classify a private copy of mount declarations. It sends no application
data or environment files to this command. Full review uses a separate private copy of the approved inputs.

**Docker can create a directory when a short bind source disappears**,
including for a read-only mount. Keep sources and their parents stable.
An empty `bind: {}` block has the same creation setting as short syntax.
Compose 5.6.1 also enables creation when a long mount omits the `bind` block.
Use long syntax with explicit `bind.create_host_path: false` if you want
to disable creation. Changing this setting can recreate a service.
Citadel preserves the operator's syntax and leaves the original files alone.

## Compare changes

Open **Config → Review changes** to compare the selected inputs with the
last confirmed deployment. Until the first deployment, Citadel compares
against the encrypted snapshot taken at link or import time. A changed environment file is listed
by path. Its values stay private. The Stack monitor checks every five
minutes and backs off while the source is unavailable. It reads the selected
Compose files first, skips removed references and follows the current
required or optional setting for approved inputs. A missing working
directory or required input shows **Missing**. New references or changes in
a file's role show **Changed**. Only a manual review reads newly referenced
inputs. A change of selection cannot turn a private dependency or data file
into a readable Compose document. Renaming the original file does not
remove this restriction. Returning to an earlier selection or rolling back
also preserves the private paths and file identities recorded since then.

The Stack tracks referenced bindings separately from file changes. After
a confirmed deployment, **Redeployment required** means a binding changed.
**Review bindings** means a source changed or became unavailable. Check
the Bindings tab before reviewing another deployment. An unsuccessful
attempt leaves the previous binding comparison in place.

**Review changes** lists added or removed binds and changes to their source
or options by service and container destination. It uses the mount that wins
after overrides. A separate warning identifies a source or parent replaced
at the same host path, even if its container destination also changed.
Check the backing storage before running Compose, even when the selected
files are unchanged. Writes inside a data directory do not count as source
edits. A change never triggers a deployment or file write.

A Host Stack starts in **Created** with deployments off. Ownership starts
in Strict mode unless you approve Automatic membership at import. It has no
confirmed release or rollback target. Citadel cannot tell who created a
container from its labels.

| Container ownership | Project deployments | What happens |
| --- | --- | --- |
| Strict | Off | Review current IDs together. Keep deploying through the CLI. |
| Strict | On | Authorized operators can deploy. New IDs still require review. |
| Automatic | Off | Eligible replacements can join after verification. Deploy through the CLI. |
| Automatic | On | Deployment and admission each require their own checks. |

Use **Review changes** before changing a linked selection. Confirm the file
order and working directory. This keeps the original comparison baseline
and fixed project identity. A changed mapping or restored database may
require a separate review. An expired review requires a fresh check.

## Edit a selected file

Open **Config → Open selected Compose documents** and select a tab. You
can switch between unchanged documents. Finish saving or choose **Close
and clear** before switching away from an unsaved draft. Only Compose YAML
can be edited. The other tabs show approved project inputs read-only, with
the same **Reveal** and **Hide** controls as the initial preview.

For a containerized executor, use a dedicated
`/srv/compose:/mnt/stack-roots/apps:rw` mount for the `apps` root and set its
access to `readWrite`. Never grant write access to `/host`. Pre-create
`/srv/compose/.citadel-recovery` on the same filesystem with mode `0700`
and the executor as its owner. Native Core uses matching host and executor
paths for `hostPath` and `executorPath`. Set the root access to `readWrite` and grant the same file permissions. The packaged Core process normally uses UID
65532 and primary GID 0. Its entrypoint adds the socket group. It needs search and write access to the project directory
and must own the existing file with the same group. Keep the journal
outside projects and workload mounts. Refuse an edit if preserving the
file's metadata would require broader permissions. Retain recovery copies
when a writer may still have the old file open. The journal has a limit
of 128 slots. If capacity, ownership, permissions or atomic exchange
cannot be verified, stop saving and check the executor. A failed
exchange can leave a reserved slot. Never delete recovery copies while
a save is unresolved. After a conflict, compare the current file and
retained versions before acknowledging the disk state. Acknowledgement
does not change the file or extend deployment approval.

If a save is interrupted, use **Check save status** with the session
that submitted it. Core can return an existing receipt even while the
Platform is offline. After reopening the Stack, use **Open selected Compose
documents** or **Check for interrupted saves** to find a pending operation.
While a save is pending, existing file tabs are disabled and reopening the
Stack hides the file list. The person who started the save or an administrator
can review the interruption. Once it clears, use **Open selected Compose
documents** to load the files again.
If the recovery review expires or the file changes again, request a fresh
review. Closing the draft clears the editor and leaves recovery pending.

A program that still has the previous file open can write to it after a
successful save. Citadel checks the retained copy and reopens the save for
review if it changes. Ask an administrator to review a conflict if the
selection or mapping has changed, or if the selected file is missing.
Recovery checks the retained copy without opening a removed document or
its replacement. Acknowledging a missing file leaves it missing.

The editor keeps an unsaved draft when container membership changes.
Finish editing before you confirm a different selection or mapping.
Confirmation closes the draft. If a save is rejected, choose **Compare
with disk** and review the current version before trying again.

## Import and container access

To adopt an existing project, open the Platform’s unmanaged Compose
projects and choose **Host files** in the import form. Verify the project name,
directory, ordered files and profiles against the original invocation.
If **Add Stack** finds an existing unmanaged project, choose **Import Stack**
to carry the project name and selected files into the import form.
For a project already linked to a Stack you can read, use **Open Stack**
to review pending containers. They cannot be imported as a second Stack.
Import leaves running and stopped containers in place. Check the Services
tab for the admitted IDs. After a reconnect, the list clears until Core
provides a fresh, authorized snapshot. An imported Stack can show real
services while still **Created**. Only a confirmed deployment establishes a
rollback target.

Strict reviews exact container IDs. Automatic is a separate administrator
decision for eligible replacements. Neither authorizes project deployment.
On import, an administrator can opt in to Automatic before reviewing the
project. This requires a match between the private Compose model and the
running or stopped containers. Citadel activates the grant only after
checking the same containers again. If this check fails, revoke the pending
grant and review current IDs. The default limits follow the approved
service settings and replica counts.

During an online CLI recreation, Automatic can admit a complete replacement
even for a single service using only `./data:/data`. The approved network,
bind identities and service settings must match across checks. When Citadel
observes an empty project, automatic recovery requires matching named
storage. After a monitoring gap with no surviving member, use **Review
current IDs**. Strict always requires review of replacements. You can
review a batch together. Existing verified services stay available while
new IDs wait for a final check.

A release review compares the actual running image IDs, settings, network
and storage with protected deployment evidence. A tag alone cannot prove
a match. If these differ, review the current IDs and the listed differences
before granting access. The comparison does not retrieve secret values.

An administrator can review a maximum number of replicas per service,
one alternative non-secret environment value at one destination, and a
private default network replacement after an observed shutdown. The last
option requires matching named storage. A missed interval or a changed
disk requires a fresh check. Never enter a credential as an alternative
literal. Revoke the current grant before changing these limits.

To control approved containers, open the Stack or use its row menu.
Choose **Start**, **Stop**, **Pause**, **Resume** or **Restart** and confirm
the Stack name. These actions work on one linked Stack at a time. Both Pause
and Resume are available because the containers can have different states.
The actions leave pending file changes on disk.

When a Stack action such as Restart loses contact with the executor,
Citadel stops the batch. If a command was sent and its outcome is unknown,
Citadel suspends access to that container. Other verified containers stay
accessible until a separate check or administrator recovery changes their
status. Check the actual state and [resolve the interrupted operation](#deploy-and-roll-back)
before starting another batch.

## Deploy and roll back

For deployment, grant the operator Stack Read, Apply, Deploy Host Stack
and Platform Host Stack Sources. Rollback also requires release access
and the rollback permission. Deploying a host bind requires an administrator.
Read access on the source mapping permits deployment of a separately
approved project. It does not permit saving a Compose file.

Coordinate with everyone who can write source files, modify a mount or
access the Docker socket. External watchers may deploy a saved file, and
another Compose process may race a reviewed update. A short bind can
recreate a missing directory, including on an absent backing disk. Stop
and verify the backing storage before continuing.

When a mount changes underneath a container, access to the affected
service can stay suspended even after its file or disk returns. Check the
backing store and preserve your data. An administrator should revoke both
approvals and retire the affected containers outside Citadel when safe.
Review the installed mapping or selection and confirm the corrected
storage before starting a replacement with your own CLI. Use **Review
current IDs** to inspect and admit the new set. A matching name alone
cannot clear a storage hold. Unaffected services keep their own access.

Choose **Review deployment** in the Stack header for a full project update. Check the listed
services, mounts, image identity, changes and expiry before confirming.
Changes to the image, command or other consumers can block a private binding. Keep a matching image available on the target
when you specify `pull_policy: never`. Coordinate shell and Citadel changes
so that a later CLI run does not overwrite a Citadel-only setting.

For sensitive values, authorize only the intended service environment
variable. Approve a verified consumer before using a secret. The preview
does not fetch the value. With `TOKEN=${TOKEN:?required}` and
`MODE=${MODE:-prod}`, bind only the missing token. Compose still applies
the selected environment files and the default for `MODE`. A revoked
binding blocks deployment until reviewed, even if a fallback exists.
Treat environment values as visible to anyone
with sufficient Docker access, including users who can run commands
inside the container.

After loading the file or selecting a shared project, choose a **Container
Registry**. Under **Build Images**, select **Use a published image**.
Enter the Compose service, choose a project under **Build**, then select a
successful run under **Published build**. If several runs share a tag, use
the short digest to identify the run. Check the repository and full manifest
digest before review. Preload that image on the target. An image
ID on the local daemon and a manifest digest identify different objects.
The selected registry and repository must still match the approved build
and you must still have access when you confirm. A preloaded image with
`pull_policy: never` does not require the registry to be online.
Changing a registry association invalidates a prior deployment review.
The override affects the private deployment copy only. Your own Compose
command continues to use the image from the original YAML.

A confirmed rollback uses the selected release's protected inputs. It can
restore literal passwords. It leaves newer host files, external resources
and live data in place. Tags and provider values can change. Docker
administrators can read container environment values. An uncertain result
blocks removal while a command can still run. Resolve conflicts against
fresh evidence before another write.

If Citadel observes another replacement or loses monitoring during a
deployment, the result can be **Unconfirmed**. Check the actual running
containers before continuing. The last confirmed rollback target stays
in place and Citadel does not repeat the command.

If a command loses its acknowledgement, use **Check operation** to look up
the recorded result, even if the Platform is now offline. This check
cannot start or repeat a deployment. If
there is no receipt, inspect the Stack history and live project before
starting a new review.
An administrator can review and retire an abandoned claim. A claim that never
received a permit has a two-minute waiting period. If a permit was issued,
wait for expiry and verify a later Linux boot on the same target. Restarting
Core or the Agent alone cannot prove a command has stopped. Inspect the
workload independently. Resolution records an unconfirmed outcome, leaves
the last confirmed release in place and requires fresh approvals when the
command might have run. It never repeats the command.

## Stop managing

To remove the link, choose **Stop managing** and type the Compose project
name. This also works when Docker is offline or the files are gone. It removes
the Stack, protected baseline, local bindings, history and reservations.
Activities remain. Keep the original CLI settings for future operations.
