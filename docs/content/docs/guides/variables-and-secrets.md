---
title: "Variables and secrets"
description: "Resolve reusable variables and protected secrets into managed workloads."
---

Citadel bindings let you attach variables and secret keys to Stacks, Deployments, and managed Swarm Services without hard-coding values in compose files or deployment forms.

## Supply a secret to an application

1. Open the Stack, Deployment, or managed Swarm Service's **Bindings** tab and select **Add Binding → Create stored secret**.
   Create a local secret with a descriptive name, such as `production-api-token`.
2. Select **Add Binding → Add secret key**, name it `API_TOKEN`, and choose that stored secret.
   Use **Environment variable** delivery.
3. Reference `API_TOKEN: ${API_TOKEN}` under the Compose service's `environment`,
   or enter `API_TOKEN=${API_TOKEN}` under **Environment** on a Deployment or an independent
   Swarm Service.
4. Save and deploy. Verify the application's authenticated operation without
   printing the secret in logs or a terminal.

If another session changes a different binding, the list refreshes and your draft stays open. If the binding you are editing changes or is deleted, Citadel warns you and disables **Save**. Copy your draft before closing the dialog, then check the latest bindings.

## After changing a binding

Saving a binding leaves running containers unchanged. When a referenced variable or secret changes, **Redeployment required** appears above the workload tabs. Select **Redeploy** on a Deployment or Stack, or **Apply** on a managed Swarm Service. The action pulses until you apply the new values or restore the original binding. A failed operation or a service-only Stack update leaves the reminder in place.

Only bindings used by the last successful full deployment count, including explicit file links. For example, changing a global `LOG_LEVEL` has no effect on a workload with its own `LOG_LEVEL`. If you see **Review bindings**, check the key in **Bindings** and confirm any changed file sources in **Config**.

For Vault secrets, Citadel tracks the provider, address, mount, path, key and version. Renaming a secret or provider or replacing the access token alone leaves the reminder unchanged. If you rotate a secret directly in Vault, redeploy the workload manually.

A new binding can override a Compose default such as `${TOKEN:-fallback}`. If the new secret uses mounted-file delivery or the Stack lacks permission to use it, **Review bindings** appears. Grant access and use environment-variable delivery before redeploying.

Managed [Swarm Services](/resources/swarm-services) support variable and
secret bindings delivered through environment variables. Reapply the Service to
use changed values. Citadel bindings resolve values for the Service specification;
they are separate from native Docker Secrets mounted into containers. The Stack
**Mounted file** delivery limitation described below still applies.

### After an upgrade

If you are upgrading from a build without binding reminders, tracking starts with the first successful full deployment of each workload.

If your previous build already tracked bindings with database migration `0031`, you may see a one-time reminder after upgrading to `0032` or later.

- Workloads using Vault secrets need one full deployment to record which Vault settings they used.
- A managed Swarm Service may still report changes to a binding you removed if it was the last binding reference and Swarm inventory confirmed the Apply before the upgrade. The next successful full **Apply** clears the obsolete reminder.

## Variables

Use a variable for non-sensitive values.

Examples:

- `IMAGE_TAG=1.4.2`
- `APP_ENV=production`
- `PUBLIC_URL=https://app.example.com`

Variables are visible in the UI, diffs, snapshots, and release metadata.

In a compose file, reference a variable by name:

```yaml
services:
  api:
    image: ghcr.io/example/api:${IMAGE_TAG}
    environment:
      APP_ENV: ${APP_ENV}
```

## Secrets

Use a secret for sensitive values.

Examples:

- `POSTGRES_PASSWORD`
- `API_KEY`
- `JWT_SIGNING_KEY`

In **Bindings**, the secret key `POSTGRES_PASSWORD` points to the stored secret `prod-db-password`. The table shows variable values and masks the password.

![Stack Bindings showing APP_ENV and IMAGE_TAG values and the masked stored secret for POSTGRES_PASSWORD](/screenshots/stack-bindings.png)
![Stack Bindings showing APP_ENV and IMAGE_TAG values and the masked stored secret for POSTGRES_PASSWORD](/screenshots/stack-bindings-dark.png)

Your compose file references the secret key:

```yaml
services:
  db:
    image: postgres:16
    environment:
      POSTGRES_PASSWORD: ${POSTGRES_PASSWORD}
```

At deploy time, Citadel resolves `POSTGRES_PASSWORD` from the stored secret
`prod-db-password`. Citadel masks secret metadata and redacts resolved values
from its operation output. The application still receives plaintext; Docker
inspection, application logs, or commands inside the container can expose it.

## Bindings in workload files

For a complete example, [configure an Nginx Stack with environment files and a secret](/guides/advanced-stack-configuration).

Open **Config → Files** on a Stack or **Config → Configuration Files** on a Deployment or Swarm Service. Select a file. **Variable references** appears below the editor when it detects placeholders. Select a line number to jump to it. If the same name appears on several lines, use the arrows to move between them.

The **Variable** and **Secret** badges match the **Bindings** tab. **Global** identifies an inherited binding. Green highlights mark variables and amber highlights mark secrets. Hover over a highlight to see the source type without revealing the value.

### Compose references

In `compose.yml`, use `${NAME}` for automatic Citadel binding resolution. The editor also recognizes `$NAME`, but that spelling alone does not request a binding at deploy time.

For example, if the selected `.env` sets `TAG=canary` and a Stack binding sets `TAG=stable`, `image: app:$TAG` uses `canary` when it is the only reference. If the document also uses `${TAG}` or `${TAG:-latest}`, Citadel supplies `stable` for both forms.

| What the editor shows | What it means |
| --- | --- |
| **Variable** or **Secret** | Citadel found a matching binding. No linking step is needed. |
| A filename and a neutral highlight | An environment file selected for **Compose interpolation** supplies the name. |
| **Checked on deploy** | A selected private file hasn't been opened. Citadel checks it during Apply. |
| **Missing** | Add a binding or supply the name in an environment file with **Compose interpolation** on. |
| **Using Compose default** or **Optional** | The expression can work without a value. For example, `${TAG:-latest}` falls back to `latest`. |

Default and alternative expressions don't receive inline highlights. Use `$$` to escape a dollar sign in Compose.

### Environment and configuration files

Citadel resolves `${NAME}` automatically in **Config → Environment** on Deployments and independent Swarm Services. In a **configuration file** or an **attached Stack environment file**, the same placeholder might belong to the application or Compose. Citadel leaves it alone until you link it.

Under **Variable references**, review the source and destination of each match. A yellow underline marks an unlinked match. You can save the file with the placeholder unchanged.

- Choose **Link variable** or **Link secret** to substitute the value at deployment. The editor highlights linked variables in green and secrets in amber.
- **Link all** appears when the current file has at least two eligible names. The number on the button counts each name once, including eligible secrets. Changed sources still require **Confirm source**.
- Choose **Unlink** to stop substitution and keep the placeholder in the file.

**Compose interpolation** controls whether a Stack environment file supplies values to `compose.yml`. It doesn't link placeholders inside the file.

Undoing a text edit restores the reviewed link if you restore the placeholder before saving. Changing a secret’s destination requires a fresh confirmation. Saving after removing the last reference drops its link.

| File | Variables | Secrets |
| --- | --- | --- |
| Private Stack environment file used only by a service through `env_file` | Yes | Environment-variable delivery only |
| Stack file with **Compose interpolation** selected, even if a service also uses it | Yes | No |
| Managed configuration file on a Web Editor Stack, Deployment or managed Swarm Service | Yes | No |

### Give only the API a database password

Create a global variable named `DB_HOST` and a Stack secret key named `POSTGRES_PASSWORD` with environment-variable delivery. Add a private environment file named `env/api.env`. Leave **Compose interpolation** off.

```dotenv
APP_ENV=production
DB_HOST=${DB_HOST}
DB_PORT=5432
DB_PASSWORD=${POSTGRES_PASSWORD}
```

Under **Variable references**, check that `DB_HOST` uses the global variable and that the Stack secret `POSTGRES_PASSWORD` maps to `DB_PASSWORD`. Choose **Link all (2)** to link both names.

![Private env/api.env with Compose interpolation off, DB_HOST linked to a global variable and POSTGRES_PASSWORD mapped to DB_PASSWORD](/screenshots/private-env.png)
![Private env/api.env with Compose interpolation off, DB_HOST linked to a global variable and POSTGRES_PASSWORD mapped to DB_PASSWORD](/screenshots/private-env-dark.png)

Reference the file only on the API service. The editor shows **Used by api** once you add the `env_file` entry.

```yaml
services:
  api:
    image: example/api:1.0
    env_file: [./env/api.env]
  worker:
    image: example/worker:1.0
```

Save and apply the Stack. The API gets four assignments. It gets no extra `POSTGRES_PASSWORD` key, and the worker gets none of these assignments. Explicit service `environment` settings take precedence. Review the destinations again if you use the same secret under another key.

### How references resolve

- A previous assignment in the same env file takes precedence for that exact spelling. In `DB_HOST=${DB_HOST}`, the key being assigned does not count as a previous assignment.
- Citadel matches Binding names without regard to case. A workload Binding takes precedence over a global one. If names in the same scope differ only by case, Citadel selects the most recently created Binding. If the workload loses access to that secret, the editor shows **Review source** and Apply stops. Citadel never switches to a global Binding automatically.
- Link simple names in unquoted or double-quoted assignments. Comments, single-quoted values, `$HOST`, `$${HOST}` and defaults such as `${HOST:-localhost}` stay outside Binding lookup. Native handling depends on the target parser. Use static paths and standard `env_file` syntax. Linked files cannot use `format: raw`. Linked values must fit on one line. Swarm service env files work best with plain `KEY=value` assignments without trailing comments.
- In managed configs, linking a spelling replaces all its eligible occurrences, including in strings and comments. To keep one occurrence literal when the same name is linked elsewhere, write `$${NAME}`. Citadel inserts text once. Escape values for the target language yourself. For example, link `${BACKEND_HOST}` in an Nginx config and leave `$host` untouched.
- **Save** records the template and its source choices. A full Apply reads current values, including rotated secrets. A Stack rollback uses the selected revision's choices with current Binding values. A literal password in that revision would instead restore the old password. New Bindings never take over unlinked expressions automatically.
- If a source disappears, changes kind, loses access, is recreated or is shadowed, Apply stops. Open the file, review the source, then choose **Confirm source** for the replacement or **Unlink**. Save and apply again.

Opening or downloading a private file returns the saved template with its placeholders intact. Committed Git files, external Docker Configs, arbitrary mounts and the generated Bindings file are outside this editor's substitution rules. For Deployments and independent Swarm Services, see [Load an environment file](#load-an-environment-file).

## Git Stack Env Files

Git stacks can use repository env files through the stack form's `Compose Env Files` field.

Use this for env files that are part of the Git source, such as `.env`, `compose.env`, or monorepo-specific env files committed beside the compose files. Citadel reads those files from the same resolved Git snapshot as the compose files, so the release records which env file paths were used.

For Compose interpolation, later sources take precedence when they define the same key.

1. Repository env files selected in **Compose Env Files**.
2. [Private attachments](/resources/stacks/git#private-environment-files) with **Compose interpolation** on.
3. Citadel bindings for referenced keys. A Stack binding takes precedence over an inherited global binding.

## Add Secret Key Vs Create Stored Secret

`Create stored secret` creates a stored secret value or external secret reference.

`Add secret key` creates a runtime secret key that points to an existing stored secret.

Usually you do both:

1. Create a stored secret named `prod-db-password`.
2. Add a secret key named `POSTGRES_PASSWORD`.
3. Select `prod-db-password` as the source for that key.
4. Reference `${POSTGRES_PASSWORD}` in your compose file.

The key and the stored secret can have the same name, but they do not have to. Keeping them separate is useful when:

- the compose file expects a specific environment name
- one stored secret is reused by multiple resources
- an external provider path/key does not match your compose environment name
- a stack or deployment needs to override a global secret key

Stored secret names must be unique. Secret keys are scoped resource bindings, so a resource can override a global secret key by using the same key name.

## External KV v2 Providers

Citadel can resolve secrets from Vault-compatible KV v2 providers, including Vault and OpenBao.

Use this when the secret value should stay in your external secret manager instead of being stored directly in Citadel.

### Create A Provider

Open **Configuration → Bindings** and create a Vault provider.

Provider fields:

- `Name`: a friendly name, for example `Production Vault`
- `Address`: the base Vault/OpenBao URL, for example `https://vault.example.com`
- `Mount Path`: the KV v2 engine mount, for example `secret`
- `Token`: a token that can read the needed KV v2 paths

Do not include `/v1` or `/data` in the mount path.

Changing the provider address, including its protocol or path, requires an
explicit token. Citadel will not reuse a stored token for a different endpoint,
either when testing the connection or saving the change.

Use **Test connection** before saving. When editing a provider, leave the token
empty to keep its stored token when the address is unchanged. Test an external secret reference as well: a valid
token does not necessarily have permission to read every path. The test reports
whether the reference resolves without displaying its value.

Correct:

```text
Address: https://vault.example.com
Mount Path: secret
```

Avoid:

```text
Mount Path: /v1/secret/data
```

### Create An External Secret

After creating the provider, create a secret with the external source.

Example Vault/OpenBao secret:

```text
Provider: Production Vault
Path: apps/api/prod
Key: stripe_api_key
Version: empty
```

If the Vault UI shows a full path like `secret/apps/api/prod`, use:

```text
Mount Path: secret
Path: apps/api/prod
```

Do not enter `secret/apps/api/prod` as the secret path, because Citadel already adds the provider mount path.

Set **Version** to pin a particular secret version, or leave it empty to use
the latest version from the provider.

### Use The External Secret

Creating an external secret only defines where the value comes from. You still need to add a runtime secret key.

Example:

```text
External stored secret:
  Name: stripe-prod
  Provider: Production Vault
  Path: apps/api/prod
  Key: stripe_api_key

Runtime secret key:
  Name: STRIPE_API_KEY
  Secret: stripe-prod
```

Your compose file references the runtime key:

```yaml
services:
  api:
    environment:
      STRIPE_API_KEY: ${STRIPE_API_KEY}
```

At deploy time, Citadel fetches the external value and injects it as `STRIPE_API_KEY`.

## Delivery Mode

Citadel supports two delivery modes.

### Environment Variable

Stacks can use secrets through Compose interpolation or [link them in a service-only environment file](#give-only-the-api-a-database-password). Deployments and managed Swarm Services receive referenced keys as container environment entries.

Compose example:

```yaml
services:
  db:
    image: postgres:16
    environment:
      POSTGRES_PASSWORD: ${POSTGRES_PASSWORD}
```

### Mounted File

The Stack binding editor exposes **Mounted file**, but Citadel does not currently
deliver these bindings. A referenced secret using
this mode fails deployment with an environment-variable delivery error;
an unreferenced binding does not create a file mount.

Use **Environment variable** for Citadel-managed secret bindings. For a Swarm
application that needs file-based secrets, create a Docker Secret from the
Platform's **Secrets** page and reference it as an external secret in Compose.
This is separate from a Citadel stored-secret binding. See
[Swarm Secrets and Configs](/resources/platforms/docker-swarm#manage-secrets-and-configs).

Mounted-file bindings are also unavailable for global entries and Deployments.

### Safety Rules

Citadel does not show external secret values in the UI.

Citadel should not write provider tokens, raw provider responses, or resolved secret values into:

- activity events
- alert events
- apply logs
- WebSocket streams
- release snapshots

If the provider token is wrong, the path is missing, or the key does not exist in the KV v2 payload, the apply fails with a redacted error.

Stack releases store a safe configuration snapshot from apply time. Variables are stored with their values because they are not sensitive. Secrets are stored only as masked metadata, such as the runtime key, stored secret name, provider name/type, external path/key/version, and delivery mode.

This means an older release still shows what configuration metadata was deployed even if a global variable or secret mapping is changed later.

### Local Secret Encryption Key

Citadel encrypts local stored secrets and external provider tokens with a dedicated secret encryption key.

Set it with:

```text
CITADEL_SECRETS_ENCRYPTION_KEY=
```

When the value is empty, Citadel generates a key at
`/app/data/secret-encryption-key` in the supplied container. A custom
`CITADEL_DATA_ROOT` changes that directory. Preserve the key with the database
using [control-plane backups](/operations/control-plane-recovery).

You can also provide your own base64-encoded 32-byte key:

```text
CITADEL_SECRETS_ENCRYPTION_KEY=<base64-32-byte-key>
```

Generate a custom key with PowerShell:

```powershell
[Convert]::ToBase64String([Security.Cryptography.RandomNumberGenerator]::GetBytes(32))
```

Or with OpenSSL:

```bash
openssl rand -base64 32
```

Keep this key outside source control and back it up with your Citadel data.
Losing or replacing it makes existing local stored secrets and provider tokens
undecryptable. Changing this key is not a way to rotate an application's password.

This key is intentionally separate from `CITADEL_JWT_KEY`. JWT signing keys may be rotated without breaking stored secrets.

## Rotate an application secret

For a local secret, create a replacement stored secret, then edit the runtime
secret key to reference it. Keep the runtime name stable so Compose or container
configuration does not need to change. The current editor supports editing
external references; it does not edit an existing local secret's plaintext value.

For an external secret, update its value in the provider. An unpinned reference
uses the latest version at the next apply; a reference with **Version** set
continues using that version until you edit it. Test the reference after changing
its provider, path, key, or version.

Review every consuming resource before changing a shared reference. Deploy the
affected workloads, verify their authenticated operations, then revoke the old
credential at the external service when no consumer needs it. Follow the
application's own password-rotation procedure: changing an environment variable
does not necessarily change an existing database user's password.

Stack rollback resolves secret references again. Keep a separate recovery plan
for credentials; an older release does not restore an old secret value.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| Missing or unresolved binding | Runtime key spelling, resource/global scope, and whether the workload references that key. |
| A changed value is not in a running container | Save the binding and reapply the consuming workload; saving alone does not update it. |
| External secret fails to resolve | Provider connectivity, token access to the exact KV v2 path, key name, and pinned version. Test the reference as well as the provider. |
| Local secrets fail after recovery | Restore the original encryption key; generating another key cannot decrypt the database's existing values. |
| Mounted file is rejected | Use the supported delivery path described under [Delivery Mode](#delivery-mode). |

## Scope And Overrides

Variables and secrets can be defined globally or on a resource.

Resource values override global values with the same name.

Example:

```text
Global:
  APP_ENV=production

Stack:
  APP_ENV=staging
```

For that stack, `${APP_ENV}` resolves to `staging`.

## Where To Configure Them

Use **Configuration → Bindings** for reusable values shared by multiple resources.

Use the stack or deployment `Bindings` tab for resource-specific values and overrides.

Resource tabs list only resource-specific entries. Global entries are inherited automatically at deploy time and remain searchable on **Configuration → Bindings**.

Use the stack `Config` tab to reference keys in compose content, for example `${IMAGE_TAG}` or `${POSTGRES_PASSWORD}`.

### Secret use authorization

Global secrets can be inherited by multiple resources. Resource-specific secrets
can be used only by their owning resource or through an authorized copy. Creating
or knowing a secret's identifier does not grant access to use it elsewhere.

## Load an environment file

Open **Config → Environment** on a Deployment or an independent Swarm Service. Choose **Load .env** or paste the assignments directly into the editor. Loading a file replaces the editor contents after confirmation if you already have entries.

```dotenv
APP_NAME=Citadel
APP_ENV=development
APP_VERSION=1.0.0
LOG_LEVEL=${LOG_LEVEL}
```

Only `LOG_LEVEL` appears under **Variable references**. The first three values go directly to the application. **Save** records the text in the workload configuration and leaves your bindings unchanged.

If `LOG_LEVEL` is **Missing**, you can still save. Open **Bindings**, add a variable named `LOG_LEVEL` with the value `debug`, then deploy or apply. The application receives `LOG_LEVEL=debug`. An unresolved reference stops the operation before Citadel replaces the container or updates the Service.

**Keep passwords and tokens in Bindings.** Literal values are visible to readers of the configuration and may appear in browser drafts. Replace credentials with references such as `DB_PASSWORD=${DB_PASSWORD}` before loading the file.

- Choose a UTF-8 file up to 256 KiB with one `KEY=value` assignment per line and unique keys. Blank lines and lines beginning with `#` stay in the editor and are skipped at runtime.
- Everything after the first `=` is value text, including quotes, spaces and inline `#` characters. Use `EMPTY=` for an empty value. Citadel does not run shell commands or expand earlier assignments.
- `${NAME}` uses the exact spelling of the effective binding. A workload binding named `HOST` takes precedence over a global `host`, so use `${HOST}` in that case. Existing bare keys still match without regard to case.
- Use `$${NAME}` to pass the literal text `${NAME}`. Citadel expands references once, leaving any placeholders inside the binding value intact.

Stacks retain private env files as encrypted revisions. Reading metadata requires Stack binding read access. Changes require binding write access. Opening or downloading stored text also requires **Reveal private env files**. A writer can replace a masked file without revealing the previous text. Applications that receive these values can read them.
