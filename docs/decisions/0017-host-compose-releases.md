# 0017 · Confirm Host releases against reviewed inputs and observed effects

**Status** · Accepted

## Context

PostgreSQL, the host filesystem and Docker cannot commit together. Another
Compose client can change the project while Citadel runs. A successful
command can therefore leave a different workload from the one reviewed.
Repeating a command after a lost response could replace containers twice.

## Decision

Apply the [durable operation rules](0005-durable-operations.md) to a
reviewed full project. Bind the review to the actor, credential, action,
target, policy and protected inputs. Recheck authority before issuing a
single-use execution permit. Record the command outcome, runtime verification
and release decision separately.

Confirm only a successful command with current authority and verified
effects, including actual image IDs, settings and storage. Watch project
inventory through settlement. Unexplained turnover or a gap in observations
prevents confirmation. Preserve the claim when completion is unknown.
Look up the receipt using the original operation and review IDs without
running Compose again.

## Consequences

The watch can detect conflicting observations but cannot identify their
author. An unconfirmed attempt leaves the previous rollback target intact.
Only a confirmed release supplies protected inputs for a newly authorized
rollback. This can restore literal secrets from the snapshot. Tags and
provider values can change, and rollback leaves newer host files and
application data in place.

## Evidence

[Deployment service](../../src/features/stacks/src/service/host_deploy.rs) ·
[Execution](../../src/infrastructure/docker/src/stacks/host_sources/launch.rs) ·
[Settlement](../../src/infrastructure/adapters/src/persistence/postgres/stacks/host/deployment.rs) ·
[Acceptance coverage](../../test/host-compose-acceptance.md#scope-of-the-safety-checks)
