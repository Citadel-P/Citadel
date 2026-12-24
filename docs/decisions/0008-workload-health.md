# 0008 · Report runtime health separately from operation results

**Status** · Accepted

## Context

A provider lookup can fail before Docker replaces a healthy container.
Conversely, an apply can finish before a new container's health check fails.
A single success flag would hide one of those facts.

## Decision

Keep the requested lifecycle, observed runtime, health assessment and latest
operation result distinct. Assess health using evidence for the applied
workload. Display a failed attempt alongside the current runtime when both
are relevant. Missing topology or coverage cannot establish a healthy result.

## Consequences

An operator may see a healthy container and a failed deployment warning at
the same time. Show the attempt's diagnostic context in Activities. A stopped
container alone cannot prove intentional inactivity. A replicated Service
with an applied zero scale is a separate, intentional case.

## Evidence

[Workload lifecycle](../specifications/workload-lifecycle.md) ·
[Deployment assessment](../../src/features/deployments/src/health.rs) ·
[Stack assessment tests](../../src/features/stacks/src/health.rs) ·
[Service assessment](../../src/features/swarm-services/src/health.rs)
