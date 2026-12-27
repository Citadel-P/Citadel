# 0020 · Load a single Host project without sharing its parent

**Status** · Accepted. Supersedes [0019](0019-host-directory-approval.md).
[0021](0021-host-compose-preview.md) updates which documents an administrator can preview.

## Context

An administrator who knows the Compose path should be able to link one
project without making its siblings discoverable. Many Compose projects
also bind existing data directories such as `./data`.

## Decision

Offer a per-Stack path in Add Stack. Configure shared directories only
through `CITADEL_STACK_HOST_ROOTS` on Core for Local or on the Agent for
Direct and Edge. This keeps filesystem access under the control of the
person operating that host and gives discovery a single source of truth.
Changing the shared list requires restarting the executor with its new
environment. An administrator may request
a preview under the existing [Host access policy](0018-host-compose-access.md).
The executor checks the directory and the declared inputs. The preview
shows names, access and availability without exposing values. Installed
mappings retain their configured permissions.

## Consequences

The short-lived project identifier refers to an exact directory and set
of eligible relative mounts. The administrator reviews the mounts and
submits the identifier when linking or importing. [The transaction](../specifications/workload-lifecycle.md#host-source-boundary)
checks the capture and attaches the mapping to one Stack. Ownership and
deployment remain separate decisions. A changed or additional data path
cannot grant itself access. Writable source mappings and absolute storage
still need explicit installation configuration.
