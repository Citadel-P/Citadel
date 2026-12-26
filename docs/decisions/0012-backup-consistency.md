# 0012 · Define workload backups by storage and consistency boundary

**Status** · Accepted

## Context

A volume can contain live database files, a stale export or ordinary static
assets. A file transfer can succeed in all three cases. Only the application
can establish whether those files represent a usable recovery point.

## Decision

Describe workload snapshots as live copies of eligible storage. The operator
owns application quiescence or a suitable native export. Citadel does not
automatically stop writers or produce a logical dump of an arbitrary workload
database. The system backup of Citadel's own PostgreSQL database has a
separate recovery contract.

## Consequences

A successful run proves neither export freshness nor application consistency.
Validate a restore against isolated data. A future database-aware backup would
need explicit engine, credential, consistency and restore verification rules
before it could offer a stronger guarantee.

## Evidence

[Backup boundaries](../specifications/backups.md) ·
[Consistency guidance](../content/docs/resources/backups.md#backup-consistency) ·
[Control-plane recovery](../content/docs/operations/control-plane-recovery.md)
