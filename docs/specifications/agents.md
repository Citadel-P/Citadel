# Direct and Edge Agents

Core authorizes the operation and selects its target. The Agent executes within
the capabilities of its connection. A healthy connection alone establishes
neither permission to perform an operation nor ownership of a Docker resource.

This document covers target selection, identity continuity and failure handling.
The [Agent protocol](../agent-protocol.md) defines message formats, proof
requirements, timeouts, limits and supported operations.

## Selecting an execution target

The [runtime router](../../src/infrastructure/adapters/src/connectors/routing/)
resolves a Platform or a specific Swarm node for the capability the caller
needs. A feature should ask for that capability even when the daemon happens
to be local. A Build Pool has its own identity and execution scope.

| Connection | Initiator | What must remain true |
| --- | --- | --- |
| Direct, signed requests | Core dials the Agent | The Agent verifies Core against its pinned public key. Connection reuse still requires authentication of each RPC opening. |
| Direct, connection-bound | Core dials the enrolled Agent | Both peers authenticate the same physical TLS connection. Core checks the target's enrolled Agent key. Replacing the socket requires a new proof. |
| Edge | The Agent dials Core | Core verifies the signed opening against the intended target and routes commands through the current session only. |

Signed Direct requests are the default. Signed messages alone provide no
transport confidentiality. The [connection-bound policy](../agent-protocol.md#direct-authentication)
requires explicit setup on both sides. A TLS-terminating proxy splits the
connection and cannot preserve its channel binding. Failure must not cause
an automatic switch to signed requests. Check [transport boundaries](../agent-protocol.md#agent-tls-and-proxy-boundaries)
when interpreting a reported connection.

## Edge enrollment and replacement

1. **Enroll.** The Agent retains its private key locally. Core checks proof of
   possession before consuming the one-use enrollment token or accepting a
   node bootstrap. The database binding outlives the network session.
2. **Finish a pending enrollment.** If the first acceptance is lost, the
   original key can finish the pending binding with valid enrollment evidence.
   Core checks target and daemon identity. The first authenticated heartbeat
   or signed reconnect closes this recovery window.
3. **Reconnect.** Verify a fresh challenge against the stored identity.
   A rejected ordinary reconnect preserves the local key and identity. On
   startup, a [changed enrollment token](../../src/agent/src/edge/identity.rs)
   resets an ordinary or Build Pool identity when its saved fingerprint
   differs. Swarm node bootstrap rotation skips that reset. Preserve
   both files and follow the [Edge operations guide](../content/docs/operations/edge-agent.md)
   when replacing a host.
4. **Activate.** [Commit the connection change](../../src/infrastructure/adapters/src/connectors/edge/intake.rs)
   before routing work. The
   [session registry](../../src/infrastructure/adapters/src/connectors/edge/sessions.rs)
   distinguishes a candidate from the active session. Activation closes the
   previous session for that target. A late disconnect from the old session
   must leave its replacement connected.

## When a host disconnects

A command might have reached Docker before its reply was lost. Reconnect
restores a route for new work. It does not authorize replaying an uncertain
mutation or forwarding terminal input to a different process. Reconcile
[durable operations](durable-operations.md) using the original attempt.
Discard observations from superseded sessions.

A Swarm manager cannot stand in for a missing node when reading node-local
storage. Check the [node restrictions](../agent-protocol.md#swarm-node-restrictions-and-capabilities)
and the [Agent guard](../../src/agent/src/edge/swarm_guard.rs) before adding
a capability. Replacing one node session must leave sibling nodes connected.

## Regression coverage

- [Signed requests](../../src/agent/src/direct/auth.rs) and [physical connection tests](../../src/agent/src/direct/binding_test.rs) cover replay rejection and binding lifetime.
- [Agent identity tests](../../src/agent/src/edge/tests.rs) cover corrupt state, interrupted writes and challenged reconnects.
- [Core session tests](../../src/infrastructure/adapters/tests/edge_sessions.rs) cover late disconnects, terminal cancellation and bounded queues.
