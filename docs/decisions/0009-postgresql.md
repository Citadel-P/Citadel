# 0009 · Support PostgreSQL 19 for the control plane

**Status** · Accepted

## Context

The database server, packaged storage layout, migration checks and recovery
tools must agree on a supported major. A running database container alone
does not establish that the connected database meets those requirements.

## Decision

Check that the connected server reports PostgreSQL major 19 before ordinary
Core startup migrations. Keep packaged recovery tooling
aligned. Treat engine maintenance separately from a Core update. This rule
applies to Citadel's own database. Workloads can run other database versions.

## Consequences

One major bounds the combinations to qualify for backup, recovery and update.
The original selection is recorded in [the PostgreSQL change](https://github.com/Citadel-P/Citadel/pull/154).
This record makes no performance claim about that choice. Moving to a different
major requires a deliberate data conversion and recovery plan. Mounting old
data under a new image or editing migration history is unsafe.

## Evidence

[Version admission](../../src/infrastructure/database/src/version.rs) ·
[Supported versions](../../src/features/primitives/src/postgres.rs) ·
[Engine maintenance](../content/docs/operations/upgrade-and-rollback.mdx#postgresql-engine-maintenance)
