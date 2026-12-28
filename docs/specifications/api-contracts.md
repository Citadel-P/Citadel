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

The private `openHostStackInput` endpoint accepts a project-relative path,
a role and exactly one of an administrator's Host selection or a linked
Stack ID. Linked requests use the stored selection and document permissions.
The response contains only the requested text and uses `no-store`.
An unsupported text preview returns a validation error (400) without file
contents. A changed project identity returns a conflict (409) and requires
fresh review.
Project lists, comparisons and document listings carry [input metadata](../decisions/0022-host-input-preview.md).

The private `reviewHostStackSource` request uses `$type` to select
`Comparison`, `Documents`, `History`, `Deployment` or `Status`. Reject
fields from other actions. The reply identifies its payload with the same
tag, with `Deployment` covering both a preview and a status lookup.
Return effective mounts with their access and creation flags and omit
host source paths. `getHostStackApprovals` reads both approval IDs in one
private response. Each approval retains its own grant and revoke actions.

Stack creation reports a duplicate display name as HTTP 409 with problem
type `stack_name_conflict`. This lets the form distinguish a name edit
from a stale source review.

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

Both VS Code launch tasks for development generate contracts before starting
Vite. The combined task waits for Core to build and become healthy. The shared
Vite task skips the npm lifecycle hook because generation has already succeeded.
Direct `npm run dev` invocations retain the generation hook. A generator
failure must block startup on either path.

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
