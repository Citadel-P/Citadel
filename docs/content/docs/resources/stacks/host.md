---
title: "Host"
description: "Link an existing Compose file tree on a Local Linux Platform and check for changes."
---

Host is a **read-only, files-only** Stack source. Use it to compare a project
with the files you linked. A link reserves the project name and records the
selection. It leaves files and Docker resources unchanged.

This implementation is limited to native Linux Core with a Local Docker
Standalone Platform. Running or stopped containers, leftover project networks
or volumes, an existing reservation, or an unverifiable target block linking.
Use [Compose import](/guides/adopting-existing-workloads) for projects already
in Docker. That flow uses Web Editor or Git.

## Enable a source root

Give Core read access to a dedicated directory under `/srv`. Each immediate
child is a separate project. Keep credentials unrelated to those projects,
Docker data, Core storage, keys, journals and backup directories outside the
root. Every authorized source maintainer can discover projects in that root.

For example, set this environment variable on the native Core process
and restart Core.

```sh
export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/srv/compose","executorPath":"/srv/compose","access":"read"}]'
```

Omitting the variable disables discovery. The two paths must match.
Core supports a Unix socket opened by Docker or passed to it by systemd.
Core checks the daemon ID and identifies the process that answers a Docker
ping before and after each read. If Add Stack reports a verification error,
check that Core connects directly to Docker, shares its mount namespace and
can inspect its executable and namespace under `/proc`. The running executable
must match `dockerd` installed in a `bin` or `sbin` directory under `/`,
`/usr` or `/usr/local`. After resolving a temporary problem, select
**Retry Host discovery** in Add Stack. Review the selection again before
linking.

Keep the packaged `/host` mount read-only. Containerized path translation, writable sources,
Direct and Edge Agents are unavailable in this version. Configuring
`readWrite` does not enable editing.

Use HTTPS directly to Core, a trusted HTTPS proxy with a loopback upstream,
or a direct authenticated loopback connection. Host operations require a
human account. Source permissions are separate from regular Stack access.

| Action | Required access |
| --- | --- |
| Discover or preview | Platform Read with HostStackSources and type-wide Stack Create |
| Link | Discovery rights and Platform Write with ManageHostStackSources |
| Compare | Stack Read and Platform Read with HostStackSources |
| Stop managing | Stack Delete and Platform Write with ManageHostStackSources |

## Link files

The Add Stack form offers Host when you have permission to link a project
and the Platform reports an eligible root. Stack readers can see the source
status. **Review changes** and **Stop managing** each require the corresponding
Platform grant from the table above.

1. Open **Stacks → Add Stack**, select the Local Platform and name the Stack.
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
Builds, includes, hooks, external providers, volume drivers, configs, secrets
and unsupported fields block review.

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
A missing object, symlink, hard-linked file, untrusted parent, submount,
out-of-project or absolute source, or overlap with a selected input blocks
review. Keep sources on the same filesystem under the configured root.
For metadata checks the root, project and parent directories must be
owned by root or the Core user and must deny group and other writes.
An application can still write *inside* its approved data directory.
Citadel never provisions the source or changes its permissions.

The Local reader uses the system Compose executable at
`/usr/libexec/docker/cli-plugins/docker-compose` to classify a private copy
of mount declarations and compare the merged destinations. It sends no
application data or environment files to this command. The reader does
not render or deploy the full project.

**Docker can create a directory when a short bind source disappears**,
including for a read-only mount. Keep sources and their parents stable.
An empty `bind: {}` block has the same creation setting as short syntax.
For long syntax without a `bind` block, the review shows **Compose default**.
Use long syntax with explicit `bind.create_host_path: false` if you want
to disable creation. Changing this setting can recreate a service.
Citadel preserves the operator's syntax and leaves the original files alone.

## Compare and remove

Open **Config → Review changes** to check the selected inputs against the
encrypted snapshot taken at link time. A changed environment file is listed
by path. Its values stay private. The Stack monitor checks every five
minutes and backs off while the source is unavailable. It reads the selected
Compose files first, skips removed references and follows the current
required or optional setting for approved inputs. A missing working
directory or required input shows **Missing**. New references or changes in
a file's role show **Changed**. Only a manual review reads those new inputs.

**Review changes** lists added or removed binds and changes to their source
or options by service and container destination. It uses the mount that wins
after overrides. A separate warning identifies a source or parent replaced
at the same host path, even if its container destination also changed.
Check the backing storage before running Compose, even when the selected
files are unchanged. Writes inside a data directory do not count as source
edits. A change never triggers a deployment or file write.

A Host Stack starts in **Created** with Strict ownership and deployments off.
It has no confirmed release or rollback target. If you run Compose yourself,
new container IDs do not acquire Stack permissions. Citadel cannot tell
who created a container from its labels.

| Container ownership | Project deployments | Availability |
| --- | --- | --- |
| Strict | Off | Files-only links. No Stack-derived container access |
| Strict | On | Unavailable. A deployment would still require separate approval of replacement IDs |
| Automatic | Off | Unavailable. Membership approval alone would grant no deployment rights |
| Automatic | On | Unavailable. The two administrator decisions are independent |

To remove the link, choose **Stop managing** and type the Compose project
name. This also works when Docker is offline or the files are gone. It removes
the Stack, protected baseline, local bindings, history and reservations.
Activities remain. Keep the original CLI settings for future operations.
