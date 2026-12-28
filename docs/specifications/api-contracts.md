# API and integration contracts

Identify which system owns a schema before editing it. The public Citadel
HTTP API, external service clients and Core/Agent messages have different
sources and verification paths.

| Boundary | Authoritative input | Derived output |
| --- | --- | --- |
| Citadel HTTP | [Server route annotations and schemas](../../src/server/src/openapi/README.md) | Internal and public OpenAPI documents, frontend resources and script SDK |
| Docker Engine | [Docker generation inputs](../../src/infrastructure/docker-api/) and [generator](../../src/tools/xtask/src/docker_api_gen.rs) | Rust Docker client and wire models |
| Vault, OpenBao, Infisical and Doppler | [Reviewed operation snapshots](../../src/infrastructure/adapters/codegen/secret-providers/README.md) | Selected Rust request and response models consumed by adapters |
| Core and Agents | [Protobuf definitions](../../src/infrastructure/contracts/proto/) | [Build-time bindings](../../src/infrastructure/contracts/build.rs) for service RPCs and Edge envelopes |

## Citadel HTTP and realtime

A handler declares operation identity, parameters, responses and exposure.
The same route factories feed the live router and exporter. Public exposure
metadata selects documentation. Handlers and middleware still enforce access.
Keep SQL rows and Docker wire models out of public DTOs. When HTTP and
WebSocket views carry the same resource, reuse the Server presentation mapping.

Test omitted, explicitly null and provided PATCH fields independently.
A schema can describe the legal JSON values without proving what a handler
does when a field is omitted. Cover permission failures and redacted errors
with HTTP tests as well as checking generated types.

Follow the [sequential generation procedure](../DEVELOPMENT.md#api-changes).
The [wrapper](../../src/tools/build/generate-api.sh) serializes invocations
that use it. A direct generator call runs outside that lock. Review schema
and generated changes together. The Rust `openapi --check` is read-only.
Finish `api:verify` before frontend checks because it temporarily regenerates
files.

## External integrations

[Shared generation](../decisions/0007-generated-contracts.md) does not erase
provider differences. OpenBao uses the Vault KV v2 projection. Validate
required fields, reject ambiguous payloads and check scope in the reader.
Keep credentials and captured operator data out of schema fixtures. Exercise
malformed and incomplete responses with [provider tests](../../src/infrastructure/adapters/src/connectors/secret_providers/reader/tests.rs).

## Agent operations

Check both Direct dispatch and Edge command mapping. Verify target authority,
message limits, cancellation and Swarm-node eligibility for each new operation.
Optional measurements must preserve absence. Keep the [protocol reference](../agent-protocol.md)
aligned with the implemented behavior. Inspect [source contract checks](../../src/infrastructure/contracts/tests/protocol_sources.rs)
and [protocol tests](../../src/infrastructure/contracts/tests/agent_protocol.rs)
alongside transport-specific tests.

[API generation tests](../../test/release/test_api_generation.py) exercise the
tooling. A clean generator diff alone cannot establish runtime interoperability.

## Host Stack files

Use the Platform-scoped `hostStackFiles` POST operation for selections and
linked file actions. Responses carry `Cache-Control: no-store`. Ordinary Stack
views expose selection and comparison metadata. Content requires a selected
input and private-file authorization. Core resolves a linked selection from
the Stack. Administrators may preview a proposed selection before saving.

Submit the reviewed revision with create or import, and `hostRevision` with
manual Apply. Save checks individual file revisions and the Stack row version.
A conflict requires a new read. After an interrupted batch compare remaining
drafts with disk before retrying. Membership review and detach also check
the Stack version. See [the HTTP fixture](../../src/server/tests/stacks_http/host.rs).
