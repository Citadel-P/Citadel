# 0003 · Separate hybrid signatures from negotiated TLS

**Status** · Accepted

## Context

A license may be verified offline. An Agent may reconnect through a proxy.
An encrypted connection alone cannot establish who signed an offline
artifact, and a valid application signature cannot describe the network path.

## Decision

Use the defined hybrid signature formats for Agent authentication and offline
licenses. Both Ed25519 and ML-DSA-44 checks must pass. Keep the two formats
and trust roots distinct. Prefer hybrid TLS key establishment where configured
and require it for [connection-bound Direct sessions](0004-direct-sessions.md).
Report only what can be established for the observed hop.

## Consequences

Keys and proofs are larger, and repeated verification has a measurable cost.
Changing a signer requires coordinating verifier trust and key custody.
A proxy reporting HTTPS does not establish the public handshake's key exchange.
No platform-wide assertion about external providers, SSH, browser sessions or
release signatures follows from these two formats.

## Evidence

[Migration change](https://github.com/Citadel-P/Citadel/pull/232) ·
[Migration evidence](../security/cryptographic-inventory/migration.md#post-quantum-readiness-by-purpose) ·
[Agent signatures](../agent-protocol.md#agent-signatures) ·
[Offline verification and rejection tests](../../src/infrastructure/adapters/src/security/licensing/verifier.rs)
