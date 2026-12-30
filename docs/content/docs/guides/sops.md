---
title: "Use SOPS environment files in a Stack"
description: "Encrypt a dotenv file with age, connect it to a Web Editor Stack and verify a rotation in a running service."
---

Give an Nginx service two environment variables from one SOPS-encrypted
file. You’ll upload the file in **Config**, then connect its age key in
**Bindings**. The same binding works for a file with dozens of variables.

You can also use this file and age credential with a [Deployment](/resources/deployments#encrypted-environment-file-sops) or an independently managed [Swarm Service](/resources/swarm-services#encrypted-environment-file-sops). Each container receives all the keys directly in its environment.

Already have an encrypted file? Start at [Install SOPS on Core](#2-install-sops-on-core).
For an existing project, see [Git and Host files](#git-and-host-files).

## Before you start

- Use an [online Docker Standalone Platform](/getting-started/first-platform)
  and a personal account that can create and deploy a Stack and open its terminal.
- You need Stack Write, Resource Bindings, Reveal private env files, and
  Execute and Use on the credential. Creating a credential also requires
  global Credential Write. See [credential permissions](/resources/credentials#access-and-delegation).
- For the sample, install [age](https://github.com/FiloSottile/age) and
  [SOPS](https://github.com/getsops/sops) on your workstation.
  Use only the test values below. Anyone who can inspect the container
  or open its terminal may be able to read its environment.

## 1. Encrypt a test file

In a new private directory outside your Git repository, run these commands
in a Linux shell.

```sh
umask 077
age-keygen -o keys.txt
recipient=$(age-keygen -y keys.txt)
printf 'APP_MODE=demo\nAPP_MESSAGE=hello-v1\n' |
  sops encrypt --input-type dotenv --output-type dotenv --age "$recipient" /dev/stdin > demo.enc.env
```

Keep **`keys.txt`** private. It contains the identity that decrypts the file.
Upload it only to **Credentials**. The public recipient in `$recipient`
is used for encryption. **`demo.enc.env`** is the encrypted file you’ll
attach to the Stack.

## 2. Install SOPS on Core

Ask an administrator to open **Administration → Instance → Tools** and
select **Install** in the SOPS row. Check the version and architecture,
then confirm **Install**. Skip this step if SOPS is already installed.

![Install SOPS dialog showing the approved Linux binary and the local file option](../../../public/screenshots/sops-install.png)
![Install SOPS dialog showing the approved Linux binary and the local file option](../../../public/screenshots/sops-install-dark.png)

Core downloads and verifies the binary. If Core can’t reach GitHub, follow
the [offline installation instructions](/operations/instance-settings#core-tools).
One installation on Core serves both local and Agent-connected Platforms.

## 3. Add the age credential

Open **Configuration → Credentials → Add Credential**. Name the credential
`sops-test`, choose **Secret Provider** under **Resource type** and select
**SOPS (age)** under **Method**.

![Secret Provider credential with SOPS (age) selected and the Upload keys.txt button](../../../public/screenshots/sops-login.png)
![Secret Provider credential with SOPS (age) selected and the Upload keys.txt button](../../../public/screenshots/sops-login-dark.png)

Select **Upload keys.txt**, choose the private file from step 1 and save
the credential. Citadel checks whether the key can decrypt the selected
files when you connect it to a Stack.

## 4. Create the Stack

Open **Stacks → Add Stack**, select the test Platform, name the Stack
`sops-test` and choose **Web Editor**. Replace `compose.yml` with the following.

```yaml
services:
  web:
    image: nginx:alpine
    cgroup: private
    security_opt:
      - no-new-privileges:true
    environment:
      APP_MODE: "${APP_MODE:?required}"
      APP_MESSAGE: "${APP_MESSAGE:?required}"
```

1. Under **Files → Add file → Upload files**, choose `demo.enc.env`.
2. Open the uploaded file and check for the **SOPS** badge. Leave
   **Compose interpolation** on so Compose can resolve both placeholders.
   The `environment` block passes the values to `web`.
3. Select **Docker Hub** under **Container Registry** and choose **Create Stack**.

![Uploaded demo.enc.env with the SOPS badge and Compose interpolation enabled](../../../public/screenshots/sops-upload.png)
![Uploaded demo.enc.env with the SOPS badge and Compose interpolation enabled](../../../public/screenshots/sops-upload-dark.png)

**SOPS credential required** is expected. The Stack is saved and ready
for its binding.

## 5. Connect the file in Bindings

Open **Bindings → Add Binding → Encrypted environment file (SOPS)**.
Choose `sops-test`. Citadel automatically tests the credential. Check for
**Verified · 2 keys** and confirm that `demo.enc.env` supplies `web`.

![Verified SOPS binding for demo.enc.env showing two keys and the web service](../../../public/screenshots/sops-binding.png)
![Verified SOPS binding for demo.enc.env showing two keys and the web service](../../../public/screenshots/sops-binding-dark.png)

Select **Add binding**. One **Encrypted file** row appears under **Local**.
Use its menu to **Test access** again at any time.

Return to **Config → Files → compose.yml** and expand **Variable references**.
Both names should point to `demo.enc.env`. Citadel shows the source of each
variable without displaying its decrypted value.

![Compose editor showing APP_MODE and APP_MESSAGE supplied by the same SOPS file](../../../public/screenshots/sops-compose.png)
![Compose editor showing APP_MODE and APP_MESSAGE supplied by the same SOPS file](../../../public/screenshots/sops-compose-dark.png)

## 6. Deploy and verify

Select **Deploy** and confirm. In **Technical logs**, look for
`Decrypted 1 SOPS file containing 2 entries.` Citadel counts individual
secret bindings separately from entries in encrypted files.

Once `web` is running, open **Services → Terminal**, select the `web`
container, choose **sh** and select **Connect**. Run this sample check.

```sh
[ "$APP_MODE" = demo ] && [ "$APP_MESSAGE" = hello-v1 ] && echo PASS || echo FAIL
```

Expect `PASS`, then disconnect. For real credentials, verify that the
application can authenticate without typing the values into a terminal.

## 7. Rotate a value

Back on your workstation, use the same directory and recipient to encrypt
a new version of the file.

```sh
recipient=$(age-keygen -y keys.txt)
printf 'APP_MODE=demo\nAPP_MESSAGE=hello-v2\n' |
  sops encrypt --input-type dotenv --output-type dotenv --age "$recipient" /dev/stdin > rotated.enc.env
```

1. In **Config → Files → demo.enc.env**, select **Replace encrypted file**
   and choose `rotated.enc.env`. Citadel keeps the original path and
   interpolation setting.
2. Select **Save Changes**. Review any prompts about the binding, then
   select **Redeploy** on the whole Stack. The running container keeps
   its previous environment until it’s replaced.
3. Reconnect to the current `web` container and check the new value.

```sh
[ "$APP_MESSAGE" = hello-v2 ] && echo PASS || echo FAIL
```

## Test a failed key and recover

For an optional failure test, run `age-keygen -o second.txt` on your
workstation. Repeat step 3 with a separate credential named `sops-wrong-key`
and upload `second.txt`.

In **Bindings**, open the **Encrypted file** row menu and choose **Edit**.
Select `sops-wrong-key`. Expect **Test failed**. You can’t save the change
because the file was encrypted for the first identity. Select **Cancel**,
then **Test access** on the original binding. It should verify again.
The running service stays unchanged.

## Git and Host files

Use the same credential and binding steps with these changes to step 4.

- **Git** — Commit only the encrypted file alongside your Compose project.
  Add its repository-relative path to **Compose Env Files**. Include it in
  any custom watch paths.
- **Host files** — Load the Compose project on a Linux Standalone Platform.
  Under **Project environment**, use **Default .env** for an encrypted
  `.env` or **Selected files** for `demo.enc.env`. When importing an
  existing Docker project, choose the credential during import so Citadel
  can verify container ownership.

If a service already uses `env_file`, keep its path in Compose.
See [encrypted environment files](/resources/stacks/sops) for service-only
files, path mappings, precedence and rollback.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| **SOPS (age)** is disabled | Check that SOPS is installed and available on Core. |
| **Add Binding** sends you back to Config | Save the Stack with the encrypted file selected for interpolation or referenced by a service’s `env_file`. |
| **Test failed** | Verify that the credential contains a private identity for a recipient of every selected file. Replace any damaged file with a valid encrypted copy. |
| A variable has the wrong value | Check for a Stack binding with the same name. It takes precedence over project files. Confirm the full deployment succeeded and reconnect to the current container. |

## Clean up

Delete the test Stack. Check **Linked resources** before deleting the test
credentials. Remove the disposable files and identities from your workstation
once you no longer need them. Keep any identities needed for real deployments
or rollbacks.
