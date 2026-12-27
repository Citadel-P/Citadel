# 0019 · Approve read-only Host directories from Citadel

**Status** · Accepted

## Context

Linking a Compose project used to require editing the environment and
restarting Core or its Agent. The executor already checks whether it can
safely read a dedicated directory on its Docker host.

## Decision

Allow a human administrator with Host management rights on a
[qualifying connection](0018-host-compose-access.md) to approve a read-only
parent directory. Core persists the approval for one Platform and daemon
after the executor verifies the directory. All project operations continue
to use a root ID and relative selectors. The executor verifies the directory
identity on each use. The installation controls writable mappings and
workload data grants.

## Consequences

Adding a directory makes its projects discoverable to authorized users
immediately. A replacement directory cannot inherit an approval. A new
approval for the same path cannot satisfy an earlier review. Removing an
unused approval changes no host files or Docker resources. A linked Stack
retains its mapping until the user stops managing it.

## Evidence

[Host source boundary](../specifications/workload-lifecycle.md#host-source-boundary) ·
[Executor checks](../../src/infrastructure/docker/src/stacks/host_sources/roots.rs) ·
[Approval transaction](../../src/infrastructure/adapters/src/persistence/postgres/stacks/host/directories.rs)
