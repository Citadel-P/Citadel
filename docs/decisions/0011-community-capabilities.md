# 0011 · Preserve Community capabilities, including backup schedules

**Status** · Accepted

## Context

A backup policy that depends on a person remembering to trigger each run
leaves gaps in routine protection. Treating every schedule as a paid workflow
would put that basic protection behind an automation entitlement.

## Decision

Include scheduled backups run by an authorized User in Community. Keep
Service Account execution and webhook-triggered backups subject to their own
capabilities. Apply the published Community commitment to established free
workflows. Verify each operation against its required capabilities and actor
permissions independently.

## Consequences

Schedules cannot all share a single paid gate. Test selection, enqueue and
dispatch as well as the UI. After a downgrade, an eligible User schedule
continues. A suspended Service Account must not silently become another actor.
This choice does not make scheduled Scripts or application updates free.

## Evidence

[Community commitment](../content/docs/overview/community-commitment.md#backup-schedules) ·
[Schedule change](https://github.com/Citadel-P/Citadel/pull/247) ·
[Authorization and licensing](../specifications/authorization-and-licensing.md) ·
[Backup policy tests](../../src/features/backups/src/policies/patch.rs)
