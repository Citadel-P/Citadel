# 0004 · Bind optional Direct sessions to one physical connection

**Status** · Accepted

## Context

High-frequency Direct calls can repeatedly pay for hybrid signatures.
Reusing a network connection alone does not establish the Agent's application
identity. A TLS proxy may present a certificate trusted for the same name.

## Decision

Keep signed RPC openings as the default. For explicitly enrolled targets,
authenticate Core and verify the Agent's separately pinned acceptance on
the same TLS connection. Bind the proofs to that connection and audience.
Renew on a new socket while existing streams drain. Never resubmit an
in-flight call on the new connection. Reject a policy mismatch without
automatic downgrade.

## Consequences

A busy connection can amortize proof costs. The loopback inventory trial
showed higher throughput in bound mode. In the fleet trial, cold health
probes took longer and typical warm rounds were similar because both modes
reuse health streams. Administrators must manage pins, and a TLS-terminating
intermediary cannot preserve this end-to-end binding.

## Evidence

[Direct session change](https://github.com/Citadel-P/Citadel/pull/234) ·
[Transport measurements and limits](../security/cryptographic-inventory/migration.md#connection-bound-direct-transport) ·
[Protocol](../agent-protocol.md#connection-bound-policy) ·
[Physical connection tests](../../src/agent/src/direct/binding_test.rs)
