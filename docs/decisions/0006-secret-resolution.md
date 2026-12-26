# 0006 · Resolve external secret values during execution

**Status** · Accepted

## Context

A workload may inherit a secret, override it locally or share a provider
credential. Copying a provider value into each saved configuration would
create independent copies with different rotation and access lifetimes.

## Decision

Keep a scoped credential and a reference. Resolve the winning binding for
the authorized consumer during execution. Check access and source revisions
again after provider I/O. Stop when a required source is missing or changed.
A previous value or shadowed global must never become an implicit fallback.

## Consequences

A provider outage can block a new apply while an existing container keeps
running. Rotation takes effect on a subsequent resolution. Rolling back a
Git commit alone cannot restore historical provider contents. Operators need
separate recovery access to critical material such as repository passwords.

## Evidence

[Binding lifecycle](../specifications/secret-bindings.md) ·
[Resolver](../../src/infrastructure/adapters/src/persistence/postgres/bindings/secret_resolver.rs) ·
[Grant and scope tests](../../src/infrastructure/adapters/tests/secret_use_authorization.rs)
