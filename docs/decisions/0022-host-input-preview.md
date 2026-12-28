# 0022 · Open individual Host project inputs in the Stack editor

**Status** · Accepted. Updates dependency visibility in [0021](0021-host-compose-preview.md).
The environment tab interaction is superseded by [0023](0023-host-environment-tabs.md).

## Context

An operator checking a service needs to see which configuration the project
uses. Returning every file on load would also send credentials to a browser
that may only need the YAML.

## Decision

Use the existing Stack file tabs and document permissions. Load a local
Compose config when selected. Require **Reveal** for environment and label
values. Only an administrator with Host management rights can do this before
linking. For linked Stacks the stored selection and approved input roles
bound the request. Recheck the declaration on the executor for each read.

Keep dependencies read-only and outside drafts, saved editor text and
query caches. Docker secrets, arbitrary mounts and directories stay hidden.
See the [Host source boundary](../specifications/workload-lifecycle.md#host-source-boundary).

## Consequences

Each tab can require a round trip to the host. A config may itself contain
credentials. The preview shows original text and never resolves bindings.
Reading a dependency grants no write, link or deployment permission.
