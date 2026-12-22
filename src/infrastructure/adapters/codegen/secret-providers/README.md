# Secret provider model generation

The operation snapshots were captured on 2026-12-22. `sources.json` pins the SHA-256 of each minimized operation file and records its source. Each file records the method, path and operation ID. Ordinary builds use the generated Rust in `../../src/connectors/secret_providers/generated/`.

From the repository root run `cargo xtask secret-provider-models`, then `cargo xtask secret-provider-models --check`. The command shares Docker's pinned OpenAPI Generator JAR, checksum, scratch directory handling and output comparison. Set `CITADEL_OPENAPI_GENERATOR_JAR` to an existing verified JAR to run offline. Use Java 21 and the repository's Rust toolchain. Docker retains its separate templates and full client generation.

## Refresh public schemas

Use a private temporary directory and a disposable Vault dev container with no external network. The generic Vault export includes mount information. Never export from an operator instance.

```bash
set -euo pipefail
tmp=$(mktemp -d)
curl -fsSL https://app.infisical.com/api/docs/json > "$tmp/inf"
curl -fsSL https://docs.doppler.com/reference/auth-me.md > "$tmp/me"
curl -fsSL https://docs.doppler.com/reference/secrets-list.md > "$tmp/list"
image=hashicorp/vault@sha256:3fd53308acccd9e4e83fde3e6c6cf5b15e0f7fac1ff7510780b8b23f5e4c3de7
id=$(docker run --network none -d --rm -e SKIP_SETCAP=true -e VAULT_DEV_ROOT_TOKEN_ID=citadel-fixture-only -e VAULT_ADDR=http://127.0.0.1:8200 "$image" server -dev)
trap 'docker rm -f "$id" >/dev/null' EXIT
for i in {1..20};do docker exec "$id" vault status >/dev/null 2>&1 && break; sleep .4; done
docker exec "$id" vault version
docker exec "$id" wget -qO- --header='X-Vault-Token: citadel-fixture-only' 'http://127.0.0.1:8200/v1/sys/internal/specs/openapi?generic_mount_paths=true' > "$tmp/vault"
python3 src/infrastructure/adapters/codegen/secret-providers/refresh.py "$tmp/inf" "$tmp/me" "$tmp/list" "$tmp/vault"
cargo xtask secret-provider-models
cargo xtask secret-provider-models --check
```

Review the snapshot diff and update the capture date. The refresh script strips descriptions and examples and follows the Vault response reference. The Rust projection checks consumed types and required fields before assigning stable component names. Doppler's list response models four example keys. The guarded projection converts them to a dictionary of computed strings. Vault exposes a generic KV data map and omits the lookup-self body schema. The checked projection supplies the KV v2 envelope and the lookup fields used by Citadel. OpenBao uses the same KV v2 contract. Health checks read status only.

The template emits borrowed login request fields, response-only deserialization and duplicate-rejecting maps. The HTTP reader and nested model fields use `Object<T>` to require named JSON fields. This prevents Serde from interpreting a positional array as a valid provider response. Only the reviewed models compile into the connectors. Validate upstream changes with `cargo test --locked -p xtask`, `SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --lib secret_providers` and the live checks in [the test guide](../../../../../test/README.md#external-secret-provider-smoke-test).
