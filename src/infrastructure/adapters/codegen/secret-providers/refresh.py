"""Refresh reviewed public schema inputs only. Never read a live secret server here."""

import hashlib
import json
import sys
from pathlib import Path

ROOT = Path(__file__).parent
OMIT = {"description", "example", "examples", "title", "deprecated", "default"}


def clean(value):
    if isinstance(value, dict):
        return {k: clean(v) for k, v in value.items() if k not in OMIT}
    return [clean(v) for v in value] if isinstance(value, list) else value


def operation(src, method, path, operation_id):
    op = src["paths"][path][method]
    if op["operationId"] != operation_id:
        raise ValueError(f"Review {path} operation, expected {operation_id}")
    content = op["responses"]["200"].get("content", {})
    response = content.get("application/json", {}).get("schema")
    if operation_id == "kv-v2-read":
        ref = response["$ref"]
        if not ref.startswith("#/components/schemas/"):
            raise ValueError("Review Vault KV response reference")
        response = src["components"]["schemas"][ref.split("/")[-1]]
    doc = {
        "openapi": src["openapi"],
        "path": path,
        "method": method,
        "operationId": operation_id,
        "response": clean(response),
    }
    if method == "post":
        doc["request"] = clean(op["requestBody"]["content"]["application/json"]["schema"])
    return (json.dumps(doc, sort_keys=True, indent=2) + "\n").encode()


def refresh(inf, me, listing, vault):
    snapshots = {}
    src = json.loads(inf.read_text())
    url = "https://app.infisical.com/api/docs/json"
    snapshots["login"] = url, operation(
        src, "post", "/api/v1/auth/universal-auth/login", "loginWithUniversalAuth"
    )
    snapshots["read"] = url, operation(
        src, "get", "/api/v4/secrets/{secretName}", "getSecretByNameV4"
    )
    for file, path, name in [
        (me, "/v3/me", "auth-me"),
        (listing, "/v3/configs/config/secrets", "secrets-list"),
    ]:
        src = json.loads(file.read_text().split("```json")[1].split("```")[0])
        url = f"https://docs.doppler.com/reference/{name}.md"
        snapshots[name] = url, operation(src, "get", path, name)

    src = json.loads(vault.read_text())
    url = "https://developer.hashicorp.com/vault/api-docs/system/internal-specs-openapi"
    snapshots["vault-read"] = url, operation(
        src, "get", "/{secret_mount_path}/data/{path}", "kv-v2-read"
    )
    snapshots["vault-self"] = url, operation(
        src, "get", "/auth/token/lookup-self", "token-look-up-self"
    )

    # Validate all operations before replacing any checked-in input.
    manifest = {}
    for name, (url, raw) in snapshots.items():
        manifest[name] = {"url": url, "sha256": hashlib.sha256(raw).hexdigest()}
        (ROOT / f"{name}.json").write_bytes(raw)
    (ROOT / "sources.json").write_text(json.dumps(manifest, indent=2) + "\n")


if __name__ == "__main__":
    refresh(*map(Path, sys.argv[1:]))
