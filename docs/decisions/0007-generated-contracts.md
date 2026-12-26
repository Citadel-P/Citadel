# 0007 · Generate reviewed HTTP models and keep policy in adapters

**Status** · Accepted

## Context

Docker publishes a large API. A secret reader consumes a few operations,
some with incomplete schemas or example keys. Generating every provider's
entire client would import endpoints and assumptions that Citadel never uses.

## Decision

Share a pinned OpenAPI generator and reproducibility checks. Docker keeps its
client templates. Secret providers use reviewed operation snapshots to generate
only the required models. OpenBao shares the Vault KV v2 contract. Adapters own
authentication, validation, time limits, response bounds and redaction.

## Consequences

Ordinary builds compile reviewed files without fetching vendor specifications.
Refreshing a schema requires inspecting the projection and generated diff.
A generated decoder can validate shape without establishing that a returned
key belongs to the requested project. Provider-specific checks still apply.

## Evidence

[Provider integration](https://github.com/Citadel-P/Citadel/pull/239) ·
[Contract ownership](../specifications/api-contracts.md) ·
[Provider refresh procedure](../../src/infrastructure/adapters/codegen/secret-providers/README.md) ·
[Provider tests](../../src/infrastructure/adapters/src/connectors/secret_providers/reader/tests.rs)
