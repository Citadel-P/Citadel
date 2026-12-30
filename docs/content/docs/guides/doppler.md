---
title: "Use Doppler secrets in a Stack"
description: "Read a Doppler secret from a Compose service, verify a rotation, and recover from a failed lookup."
---

Give a Stack's `web` service a `DB_PASSWORD` environment variable from a
Doppler key named `DATABASE_PASSWORD`. You'll use a disposable Nginx container
to check the value without printing it. No database or published port is needed.

## Before you start

- Use a test project in Doppler and an [online Docker Standalone Platform](/getting-started/first-platform).
  Citadel Core needs HTTPS access to `api.doppler.com`.
- You need permission to create and deploy a Stack and open its terminal.
  Creating and testing a credential requires global Credential Write and Manage Credentials.
  Adding the binding requires Read and Use on the credential, Write on the Stack
  and global Binding Write. See [credential permissions](/resources/credentials#access-and-delegation).
- Use only the sample values below. Anyone who can inspect the container or
  open its terminal may be able to read its environment.

## 1. Prepare Doppler

1. Open the `dev` config in a test project named `citadel-test`.
2. Add `DATABASE_PASSWORD` with the value `hello-from-doppler-v1` and save.
3. In the same config, open **Access → Generate**. Name the token
   `citadel-stack-test`, leave write access off and select **Generate Service Token**.
   Copy the token securely for the next step.

A [Doppler Service Token](https://docs.doppler.com/docs/service-tokens) grants
access to one config. Check the [reserved keys](https://docs.doppler.com/docs/secrets#reserved-secrets)
`DOPPLER_PROJECT` and `DOPPLER_CONFIG` for the exact identifiers. For example,
if your config is `dev_local` in the `dev` environment, use `dev_local` in Citadel.

## 2. Connect Citadel to Doppler

Open **Configuration → Credentials → Add Credential**. Name the credential
`doppler-test` and complete the form.

| Field | Value |
| --- | --- |
| Resource type | **Secret Provider** |
| Method | **Doppler** |
| Destination | `https://api.doppler.com` (fixed) |
| Project | `citadel-test` |
| Config | `dev` |
| Service Token | The read-only token from step 1 |

![Doppler credential for the dev config of citadel-test with the Service Token masked](../../../public/screenshots/doppler-login.png)
![Doppler credential for the dev config of citadel-test with the Service Token masked](../../../public/screenshots/doppler-login-dark.png)

Select **Create Credential**. If **Test connection** reports **Token verification
unavailable**, the scoped token may still work. **Test access** in step 4
checks the actual key, project and config.

## 3. Create the Stack

Open **Stacks → Add Stack**. Select your test Platform, name the Stack
`doppler-test` and choose **Web Editor**. Under **Files**, replace the contents
of `compose.yml` with the following.

```yaml
services:
  web:
    image: nginx:alpine
    environment:
      DB_PASSWORD: ${DB_PASSWORD}
```

The left side names the container variable. The placeholder on the right
names the Citadel binding you'll create next. Only the binding needs to know
the Doppler key.

Select **Docker Hub** under **Container Registry**, then **Create Stack**.
Wait to deploy until you've added the binding.

## 4. Bind and test the secret

Open the Stack's **Bindings** tab and select **Add Binding → Secret**.

| Field | Value |
| --- | --- |
| Source | **Doppler · doppler-test** |
| Secret key | `DATABASE_PASSWORD` (case-sensitive) |
| Binding name | Change the suggestion to `DB_PASSWORD` |

![Stack binding mapping DB_PASSWORD to the Doppler key DATABASE_PASSWORD](../../../public/screenshots/doppler-binding.png)
![Stack binding mapping DB_PASSWORD to the Doppler key DATABASE_PASSWORD](../../../public/screenshots/doppler-binding-dark.png)

Select **Test access**. Citadel reads the key without displaying its value.
Once access is verified, select **Add secret**. Return to **Config → Files**
and check that **Variable references** identifies `DB_PASSWORD` as a **Secret**.

![Compose file with DB_PASSWORD recognized as a Stack secret in Variable references](../../../public/screenshots/doppler-compose.png)
![Compose file with DB_PASSWORD recognized as a Stack secret in Variable references](../../../public/screenshots/doppler-compose-dark.png)

## 5. Deploy and verify

Select **Deploy** and confirm the Stack name. Once `web` is running, open
**Services → Terminal**, select the `web` container, choose **sh** and
select **Connect**. Run this check with the sample value.

```sh
[ "$DB_PASSWORD" = "hello-from-doppler-v1" ] && echo PASS || echo FAIL
```

Expect `PASS`. Select **Disconnect**. For a real password, verify that the
application can authenticate without entering the password in a terminal.

## 6. Rotate the test value

1. In Doppler, change `DATABASE_PASSWORD` to `hello-from-doppler-v2` and save.
   The running container keeps the first value. The change alone won't trigger
   a deployment or a reminder in Citadel.
2. Select **Redeploy** on the whole Stack. This reads the latest value from
   Doppler. Restarting an existing container reuses its environment.
3. Reconnect to the current `web` container and run the second check.

```sh
[ "$DB_PASSWORD" = "hello-from-doppler-v2" ] && echo PASS || echo FAIL
```

A second `PASS` confirms rotation without editing Compose or the binding.

## Test a failed lookup and recover

Delete **only the disposable test key** from Doppler and save. Select
**Redeploy** on the Stack. Check **Activities** for the failure. Citadel
stops before applying Compose if it can't resolve the secret. The previous
container can keep running with the last value, so the `v2` check can still pass.

Restore `DATABASE_PASSWORD` in the same config, test access again and redeploy.
Deleting a key from Doppler leaves previously injected values in running
containers. Revoke a compromised credential at the service that issued it.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| The project or config doesn't match | Compare the credential with the token's exact project and config. To change the saved scope, create a new credential and select it in the binding. |
| **Test access** reports a missing key or denied access | Check the spelling and case of `DATABASE_PASSWORD` in the token's config. Check that the Service Token is still valid. |
| Access succeeds but the terminal prints `FAIL` | Check that Compose references `${DB_PASSWORD}`, verify the last Stack deployment succeeded and reconnect to the current `web` container. |

## Clean up

Delete the test Stack. Check **Linked resources** before deleting the test
credential in Citadel. Revoke the test Service Token in Doppler and remove the
sample key.
