# 0015 · Keep Host files in the Stack lifecycle

**Status** · Accepted. [0016](0016-host-file-access.md) supersedes the administrator-only selection and write rule.

## Context

A Compose project can predate Citadel and change over SSH. Its display name,
Docker project name, file contents and running container IDs can all differ
independently. A healthy release cannot be reconstructed by rereading the path.

## Decision

Host selects files on the Platform executor. The executor checks access and
uses Compose to render the selected profiles and paths. It maps relative
binds and file-backed objects to the host before admission. Generated
overrides, credentials and binding values stay in the private work area.
Core uses the existing import, Apply, release, drift and update paths.

A single row per Host Stack reserves the daemon and project across Platform
aliases, retains the initial comparison reference and stores observations
independently of settings. Protected Stack file revisions hold the selected
deployment inputs. A successful full Apply advances the deployed reference.
An SSH edit, file save, inventory event or partial rollout cannot advance it.

Directory selection and writes require an administrator. The executor also
requires an explicit writable mapping for saves. The narrow file operation
allows an operator to compare or edit selected inputs independently of
deployment. Detach releases the reservation and history without invoking
Docker, even if the Platform is offline.

## Consequences

The operator can keep managing files outside Citadel. Disk changes pause
automatic deployment and repair until the source matches a verified deployment.
Rollback preserves disk edits. Live data, mounted configuration and external
secrets remain the operator's responsibility. The periodic pass adds bounded
work to the existing leased Stack monitor.

## Evidence

See [Stack lifecycle](../specifications/workload-lifecycle.md),
[executor checks](../../src/infrastructure/docker/src/stacks/host/tests.rs)
and [HTTP scenarios](../../src/server/tests/stacks_http/host.rs).
