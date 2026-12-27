---
title: "Host"
description: "Manage a Linux Compose project in place, review external edits and deploy approved changes."
---

Use **Host** to link existing Compose files, reserve the project name and
monitor changes on a Linux Standalone Platform. Linking leaves files, containers,
networks and volumes unchanged. This source is available in Community.

Choose **Stacks → Add Stack** when the project has no Docker resources.
Running or stopped containers, project networks or volumes and an existing
reservation block an empty link. For a project already running in Docker,
choose **Import Stack → Host** on the unmanaged Compose project. See the
[adoption guide](/guides/adopting-existing-workloads) for other source types.

## Enable a source root

Give Core or the selected Agent read access to a dedicated directory under `/srv`. Each immediate
child is a separate project. Keep credentials unrelated to those projects,
Docker data, Core storage, keys, journals and backup directories outside the
root. Every authorized source maintainer can discover projects in that root.

For example, set this environment variable on the native Core process
and restart Core.

```sh
export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/srv/compose","executorPath":"/srv/compose","access":"read"}]'
```

Omitting the variable disables discovery. Use matching paths for native Core.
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
Use `/host/srv/compose` as the executor path for `/srv/compose`. The process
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
Configure a Direct or Edge root on the Agent. It must connect over TLS.
Build-only and Swarm-node Agents cannot act on Host sources.

Use HTTPS directly to Core, a trusted HTTPS proxy with a loopback upstream,
or a direct authenticated loopback connection. Host operations require a
human account. Source permissions are separate from regular Stack access.

| Action | Required access |
| --- | --- |
| Discover or preview | Platform Read with HostStackSources and type-wide Stack Create |
| Link or import | Discovery rights and Platform Write with ManageHostStackSources |
| Compare | Stack Read and Platform Read with HostStackSources |
| Change selection or review IDs | Compare rights, Stack Write and Platform Write with ManageHostStackSources |
| Reveal documents | Compare rights, Stack Write, ReadStackBindings and RevealPrivateEnvFiles |
| Save one document | Reveal and change selection rights on a writable mapping |
| Enable or revoke a decision | Administrator with management rights |
| Deploy | Compare rights, ApplyStack, DeployHostStack, reviewed approval and resource access |
| Roll back | Deployment rights, RollbackStack and ViewStackReleases |
| Stop managing | Stack Delete and Platform Write with ManageHostStackSources |

## Link files

The Add Stack form offers Host when you have permission to link a project
and the Platform reports an eligible root. Stack readers can see the source
status. **Review changes** and **Stop managing** each require the corresponding
Platform grant from the table above.

1. Open **Stacks → Add Stack**, select a Linux Standalone Platform and name the Stack.
2. Select **Host**, choose the root and click **Find projects**. Choose a project or type its immediate directory name. Discovery stops after 100 candidates or the scan limit. Nested files require an explicit path.
3. Enter the exact Compose project name. This is the name you would pass to `docker compose -p`. Enter one project-relative YAML path per line, in the order you would pass `-f`. Include overrides explicitly.
4. Choose the working directory and profiles. Leave the directory blank for the first Compose file's parent or enter `.` for the project root. **Default** tracks the working directory's `.env`, including absence. **Selected files** tracks the listed files in order. **None** skips project environment files. Service `env_file` inputs are tracked separately.
5. Click **Review selection** and save within five minutes. Changing the selection, editing a file or changing the credential requires a fresh review.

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
destinations. It never displays those files as Compose documents.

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
Another service can still require the file.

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

Reserve both paths on the executor. Replace the earlier example with this
configuration before linking.

```sh
export CITADEL_STACK_HOST_ROOTS='[{
  "id":"apps", "hostPath":"/srv/compose", "executorPath":"/srv/compose", "access":"read",
  "dataSources":[
    {"projectDirectory":"photos","path":"data","kind":"directory","access":"readWrite"},
    {"projectDirectory":"photos","path":"config.yml","kind":"file","access":"read"}
  ]
}]'
```

Each data entry names an exact project-relative object. Its access setting
limits the mode a Compose declaration may request. Core checks metadata
only. It never reads the contents of a configured data file or walks a
data directory. Keep every application data path reserved even when it is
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
For metadata checks the root, project and parent directories must be
owned by root or the Core user and must deny group and other writes.
An application can still write *inside* its approved data directory.
Citadel never provisions the source or changes its permissions.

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

For a containerized executor, use a dedicated
`/srv/compose:/mnt/stack-roots/apps:rw` mount for the `apps` root and set its
access to `readWrite`. Never grant write access to `/host`. Pre-create
`/srv/compose/.citadel-recovery` on the same filesystem with mode `0700`
and the executor as its owner. Native Core uses matching host and executor
paths. Set the root access to `readWrite` and grant the same file permissions. The packaged Core process normally uses UID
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
projects and choose **Host** in the import form. Verify the project name,
directory, ordered files and profiles against the original invocation.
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
An administrator can review a maximum number of replicas per service,
one alternative non-secret environment value at one destination, and a
private default network replacement after an observed shutdown. The last
option requires matching named storage. A missed interval or a changed
disk requires a fresh check. Never enter a credential as an alternative
literal. Revoke the current grant before changing these limits.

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

Use **Review deployment** for a full project update. Check the listed
services, mounts, image identity, changes and expiry before confirming.
Changes to the image, command or other consumers can block a private binding. Keep a matching image available on the target
when you specify `pull_policy: never`. Coordinate shell and Citadel changes
so that a later CLI run does not overwrite a Citadel-only setting.

For sensitive values, authorize only the intended service environment
variable. Approve a verified consumer before using a secret. The preview
does not fetch the value. Treat environment values as visible to anyone
with sufficient Docker access, including users who can run commands
inside the container.

To use a published image, expand **Registry and published images**.
Select the registry, service, build project and successful run. Check the
repository and manifest digest. Preload that image on the target. An image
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
