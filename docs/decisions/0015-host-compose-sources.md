# 0015 · Keep Compose projects in their existing host directories

**Status** · Accepted. [0019](0019-host-directory-approval.md) adds an administrator option for read-only directory setup.

## Context

Operators already edit files and run Compose on the Docker host. Moving a
project into Core storage would give them two copies to maintain and could
change how relative environment files and bind mounts resolve. A project
directory can also contain application data that a Stack reader should
never see.

## Decision

Following [0002](0002-execution-boundary.md), configure dedicated parent
directories on the Linux Standalone executor through `CITADEL_STACK_HOST_ROOTS`.
The browser selects a directory ID and relative paths. Local Core or the
Direct or Edge Agent verifies the daemon, mounts and project directory.
Access defaults to read-only. Packaged executors keep `/host` read-only
and require a separate writable mount for editing.

Save one selected document by atomic exchange on the same filesystem.
Keep the displaced file in the recovery journal because an external editor
can still write to its open copy after the exchange. A later change to
that copy can reopen the save for review.

Use the supported Compose plugin on private copies of approved inputs for
model operations. Preserve file order, working directory and bind creation
settings. Allow short binds such as `./data:/data` only for existing objects
with matching project, path, kind and access grants. Check their identities
without reading application data.

## Consequences

Operators can keep using the CLI and choose a suitable parent directory.
`/srv/compose` is an example. Files-only linking remains available without
a verified plugin. Import and deployment require one. A source comparison
never deploys changes. Because Docker can create a missing short bind source
after the last check, operators must keep backing storage stable during
deployment. Rewriting the bind to disable creation could recreate a service.

## Evidence

[Directory setup](../content/docs/resources/stacks/host.md#enable-a-source-root) ·
[Root checks](../../src/infrastructure/docker/src/stacks/host_sources/roots.rs) ·
[Editor recovery tests](../../src/infrastructure/docker/src/stacks/host_sources/editor/tests.rs) ·
[Bind checks](../../src/infrastructure/docker/src/stacks/host_sources/binds.rs) ·
[Executor tests](../../src/infrastructure/docker/tests/host_executor.rs)
