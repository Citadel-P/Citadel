# 0005 · Give accepted operations a lifetime independent of the client

**Status** · Accepted

## Context

Docker may finish a replacement while the browser disconnects or a database
write fails. Treating every lost response as a failed operation could lead
to a second replacement or a repeated restore.

## Decision

Persist ownership and hand execution to an owned task. Closing a progress
stream stops observation. Explicit cancellation, where supported, follows the
operation's own cleanup rules. Retry persistence of a known result separately
from execution. Reconcile uncertain work against the original attempt.

## Consequences

A caller can return later and recover the outcome. A claim can also remain
held while a target is unreachable. This requires recovery workers and
operator visibility into retained ownership. Interactive terminals have
different lifetimes because the connection owns the interactive session.

## Evidence

[Durable operations](../specifications/durable-operations.md) ·
[Deployment regressions](../../src/features/deployments/src/service/tests.rs) ·
[Completion retry implementation](../../src/features/execution/src/completion.rs)
