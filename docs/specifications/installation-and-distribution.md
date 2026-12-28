# Installation and distribution

A release can be published while an installation still runs an earlier image.
Establish which artifact was selected, which daemon owns the installation and
whether Core completed startup before interpreting a version or readiness report.

## From source to a running instance

[Version identity](../DEVELOPMENT.md#build-version-metadata) comes from the
repository resolver. [Release publication](../release-publication.md) owns
artifact checks and publication. Deployment is a separate operation. An
installer smoke test using an already published image cannot verify a change
to Core on a development branch. Record the actual image and source revision
when qualifying a candidate.

| Installation path | Preconditions and state |
| --- | --- |
| [Automatic Linux](../../deploy/install/install.sh) | Fresh installation on the local rootful Linux daemon. Check the destination, existing project containers and known data volumes. Verify the downloaded Compose checksum before creating private files. |
| [Manual Linux](../content/docs/getting-started/quick-start.mdx) | Select the intended engine and keep Compose inputs and environment private. Preserve the generated or chosen database password across restarts. |
| [Rootless Docker](../content/docs/getting-started/install.mdx#rootless-docker) | Use the daemon owner's account and socket. Map its actual Docker data directory under the matching read-only host path. Rootful and rootless engines have different storage. |
| [Windows with WSL 2](../content/docs/getting-started/quick-start.mdx) | Use the manual path in the integrated distribution. Check that the installation account can reach Docker Desktop's Linux engine. Before first startup, remove the managed update setting and mount as documented. Expect manual updates. |

The [packaged Compose definition](../../deploy/install/docker-compose.yml)
and its installer checksum must move together. The automatic path refuses
known existing state. If startup fails after creation, retain the installation
directory, environment and volumes. Repeated fresh setup can obscure the
original failure or attach a different database.

## Host Stack storage

Rootful installations keep `/:/host:ro` and add a single writable bind from
`/srv/citadel/stacks` to `/mnt/stack-roots/default`. The automated installer
creates a private directory and refuses existing trees. Generated Platform
Agent commands include the same mapping. Build agents and rootless Core
installations omit it. The updater accepts the exact bind on rootful Core,
checks the running mount and continues to accept installations without it.
[Host file permissions](../decisions/0016-host-file-access.md) still apply.

## First use and continuity

1. Verify [database admission](../decisions/0009-postgresql.md) and Core
   readiness. PostgreSQL data and Core data have separate lifetimes. Keep
   the database paired with its keys and preserve externally supplied keys.
2. [First-run setup](../content/docs/getting-started/first-run-setup.md)
   creates the first administrator. There is no default login. Remove
   unattended bootstrap material as documented after setup succeeds.
3. Verify the intended Docker Platform separately. A reachable UI cannot
   establish Docker socket access, node coverage or host package visibility.
   [Rootless package checks](../content/docs/operations/host-package-updates-rootless.md)
   need their own filtered socket and host permissions.
4. Before managed replacement, validate [registration and update eligibility](application-updates.md).
   Registration ties an installation to its inputs and storage. Preserve
   journals and checkpoints when ownership is unresolved.

## Verification

Use [installer fixtures](../../test/release/test_installer.py),
[bootstrap tests](../../src/server/tests/bootstrap_process.rs),
[update setup checks](../../test/release/test_update_setup.py) and
[recovery storage tests](../../test/release/test_recovery_storage.py).
The installer fixtures substitute a Docker command for the real engine.
Use disposable projects and volumes for fresh installation, interrupted
startup and restart checks. Verify Docker Desktop integration and browser
access from Windows separately. Keep publication credentials out of fixtures.
