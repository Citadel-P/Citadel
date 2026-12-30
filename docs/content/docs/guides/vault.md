---
title: "Use Vault or OpenBao secrets in a Stack"
description: "Read a KV v2 secret from a Compose service, rotate it, pin an older version and recover from a failed lookup."
---

Give an Nginx container a `DB_PASSWORD` environment variable from the `PASSWORD`
field of a KV v2 record. You'll verify which version reached the container
without printing the value. No database or published port is needed.

## Before you start

- Use an [online Docker Standalone Platform](/getting-started/first-platform)
  where you can create and deploy a Stack and open its terminal.
- Creating and testing a credential requires global Credential Write and Manage
  Credentials. Adding the binding requires Read and Use on the credential,
  Write on the Stack and global Binding Write. See [credential permissions](/resources/credentials#access-and-delegation).
- Use only disposable test values. Anyone who can inspect the container or
  open its terminal may be able to read its environment.

The commands below start a temporary HashiCorp Vault server. If you already
have a test Vault or [OpenBao KV v2](https://openbao.org/api-docs/secret/kv/kv-v2/)
mount, create a fresh record with the values in step 1 and obtain a token that
can read it. Use your server's HTTPS URL in step 2. Run the later rotation and
recovery steps in your provider's UI on that test record only.

## 1. Prepare a test record and token

Run these commands in Bash on the Docker host running your **test Citadel Core**.
Use `docker ps` to identify Core's private [Docker network](https://docs.docker.com/engine/network/drivers/bridge/).
Replace `citadel_default` below with its name.

```bash
docker ps --format 'table {{.Names}}\t{{.Networks}}'
```

[Vault dev mode](https://developer.hashicorp.com/vault/docs/concepts/dev-server)
uses HTTP, starts unsealed and stores everything in memory. Use it only on an
isolated test network. Stopping the container erases the test data.

```bash
core_network=citadel_default
docker run -d --rm --name citadel-vault-test \
  --network "$core_network" \
  -e VAULT_ADDR=http://127.0.0.1:8200 \
  -e VAULT_DEV_ROOT_TOKEN_ID="$(openssl rand -hex 32)" \
  -e SKIP_SETCAP=true \
  hashicorp/vault:2.2.3 server -dev -dev-listen-address=0.0.0.0:8200

vault_test() {
  docker exec -i citadel-vault-test sh -c \
    'export VAULT_TOKEN="$VAULT_DEV_ROOT_TOKEN_ID"; exec vault "$@"' sh "$@"
}
vault_test status
```

Wait for `Sealed` to read `false`. Keep this shell open for the rest of the
guide. The helper uses the development root token inside the Vault container.

Write version 1 under the default `secret` mount. Create a
[policy](https://developer.hashicorp.com/vault/docs/commands/policy/write)
that grants read access to this record and issue a
[two-hour token](https://developer.hashicorp.com/vault/docs/commands/token/create)
for Citadel.

```bash
vault_test kv put -mount=secret citadel/database PASSWORD=hello-from-vault-v1

vault_test policy write citadel-test - <<'POLICY'
path "secret/data/citadel/database" {
  capabilities = ["read"]
}
POLICY

vault_test token create -policy=citadel-test -ttl=2h -field=token
echo
```

Copy the last command's token securely. Only this scoped token goes into Citadel.

## 2. Connect Citadel to Vault

Open **Configuration → Credentials → Add Credential**.

| Field | Value |
| --- | --- |
| Name | `vault-test` |
| Resource type | **Secret Provider** |
| Method | **Vault / OpenBao · KV v2** |
| Destination | `http://citadel-vault-test:8200` for the disposable server |
| Mount path | `secret` |
| Vault token | The scoped token from step 1 |

**Core connects to Vault.** Inside Core's container, `127.0.0.1` points back
to Core. The container name works because both containers share a private network.
Acknowledge the HTTP warning only for the isolated development server.

![Vault credential using the container name, secret mount and a masked token](../../../public/screenshots/vault-login.png)
![Vault credential using the container name, secret mount and a masked token](../../../public/screenshots/vault-login-dark.png)

Select **Test connection**, then **Create Credential**. A successful connection
test verifies the token. Some servers restrict token lookup. **Test access** in
step 4 checks the specific record and field.

## 3. Create the Stack

Open **Stacks → Add Stack**. Select your test Platform, name the Stack
`vault-test` and choose **Web Editor**. Under **Files**, replace `compose.yml`
with the following.

```yaml
services:
  web:
    image: nginx:alpine
    environment:
      DB_PASSWORD: ${DB_PASSWORD}
```

Select **Docker Hub** under **Container Registry**, then **Create Stack**.
Wait to deploy until the binding is ready.

## 4. Bind the secret

Open the Stack's **Bindings** tab and select **Add Binding → Secret**.

| Field | Value |
| --- | --- |
| Source | **Vault / OpenBao · vault-test** |
| Secret path | `citadel/database` |
| Secret key | `PASSWORD` (case-sensitive) |
| Version | Leave empty for the latest version |
| Binding name | Change the suggestion to `DB_PASSWORD` |

The [KV v2 API](https://developer.hashicorp.com/vault/api-docs/secret/kv/kv-v2)
uses `secret/data/citadel/database` in the policy. Citadel supplies the mount and
`data` segment, so enter only `citadel/database` in **Secret path**.

![Local Stack binding mapping DB_PASSWORD to the latest PASSWORD field in citadel/database](../../../public/screenshots/vault-binding.png)
![Local Stack binding mapping DB_PASSWORD to the latest PASSWORD field in citadel/database](../../../public/screenshots/vault-binding-dark.png)

Select **Test access**, then **Add secret**. Under **Config → Files**, check
that **Variable references** identifies `DB_PASSWORD` as a **Secret**.

## 5. Deploy and verify

Select **Deploy** and confirm the Stack name. Open **Services → Terminal**,
select the running `web` container, choose **sh** and select **Connect**.
Run the following check in the container.

```sh
[ "$DB_PASSWORD" = "hello-from-vault-v1" ] && echo PASS || echo FAIL
```

Expect `PASS`. Disconnect from the terminal.

## 6. Rotate the value

In the host shell, write version 2 to the same test record.

```bash
vault_test kv put -mount=secret citadel/database PASSWORD=hello-from-vault-v2
```

The running container keeps version 1. A provider change alone doesn't trigger
a deployment or a reminder in Citadel. Select **Redeploy** on the whole Stack
to read the latest value. A container restart reuses the old environment.

Reconnect to the current `web` container and check for `PASS`.

```sh
[ "$DB_PASSWORD" = "hello-from-vault-v2" ] && echo PASS || echo FAIL
```

## 7. Pin a previous version

In **Bindings**, open the row menu for `DB_PASSWORD` and select **Edit**.
Citadel fills in the provider, path and key. For a shared reference, choose
**Change for this binding** to keep other bindings on their current reference.

Set **Version** to `1`. Select **Test access**, then **Save**.

![Edit secret dialog with the Vault reference pinned to version 1](../../../public/screenshots/vault-version.png)
![Edit secret dialog with the Vault reference pinned to version 1](../../../public/screenshots/vault-version-dark.png)

Redeploy the Stack and repeat the version 1 check from step 5. It should pass
even though version 2 is newer. Clear **Version**, save and redeploy again.
Verify that the version 2 check passes before continuing.

## Test a failed lookup and recover

On the disposable server, [soft-delete version 2](https://developer.hashicorp.com/vault/docs/commands/kv/delete).
Use this command only if version 2 is still the latest test version.

```bash
vault_test kv delete -mount=secret -versions=2 citadel/database
```

Select **Redeploy** and check **Activities**. Citadel stops before applying
Compose when the lookup fails. It won't fall back to version 1. The previous
container can remain healthy with the value it received on its last deployment.

[Restore the deleted version](https://developer.hashicorp.com/vault/docs/commands/kv/undelete)
in the host shell.

```bash
vault_test kv undelete -mount=secret -versions=2 citadel/database
```

Select **Test access** from the binding's row menu, redeploy and repeat the
version 2 check. Expect `PASS`.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| **Could not complete the connection test** | Check the URL from Core's network. If the test Vault container is already running on another bridge, attach it with `docker network connect "$core_network" citadel-vault-test` and use its container name. |
| **Test access** fails | Check the token's expiry, the KV v2 policy path, the exact field name and whether the selected version is available. |
| The container still uses the previous value | Check for a pinned version, verify that the whole Stack redeployed successfully and reconnect to the current container. |

## Clean up

Delete the test Stack. Review **Linked resources** before deleting the test
credential in Citadel. For the disposable server, run the following in the host shell.

```bash
docker stop citadel-vault-test
unset -f vault_test
unset core_network
```

If you used an existing test server, revoke the scoped token and remove only
the test record and policy you created.
