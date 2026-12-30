---
title: "Variables and secrets"
description: "Resolve reusable variables and protected secrets into managed workloads."
---

Citadel bindings let you attach variables and secret keys to Stacks, Deployments, and managed Swarm Services without hard-coding values in compose files or deployment forms.

## Supply a secret to an application

1. Open the Stack, Deployment or managed Swarm Service and select **Bindings → Add Binding → Secret**.
2. Under **Source**, choose **Citadel encrypted secret**. Enter `API_TOKEN` as the **Binding name**, enter the value and save. To reuse a saved definition, select **Existing secret**, choose a saved secret and confirm or edit the suggested binding name.
3. Reference `API_TOKEN: ${API_TOKEN}` under the Compose service’s `environment`, or enter `API_TOKEN=${API_TOKEN}` under **Environment** on a Deployment or managed Swarm Service.
4. Save and deploy. Verify authentication without printing the secret.

If another session changes a different binding, the list refreshes and your draft stays open. If the binding you are editing changes or is deleted, Citadel warns you and disables **Save**. Copy your draft before closing the dialog, then check the latest bindings.

## After changing a binding

Saving a binding leaves running containers unchanged. When a referenced variable or secret changes, **Redeployment required** appears above the workload tabs. Select **Redeploy** on a Deployment or Stack, or **Apply** on a managed Swarm Service. The action pulses until you apply the new values or restore the original binding. A failed operation or a service-only Stack update leaves the reminder in place.

The button stops pulsing while the Platform is offline or **Review bindings** is visible. Your changes stay pending. Check the key in **Bindings** and confirm any changed file sources in **Config**. Once the Platform is online and the bindings are available, the button pulses again if you still have changes to apply.

Only bindings used by the last successful full deployment count, including explicit file links. For example, changing a global `LOG_LEVEL` has no effect on a workload with its own `LOG_LEVEL`.

For external secrets, Citadel tracks the provider, credential, scope, path, key and applicable version. Renaming a secret or credential, rotating the login or changing a remote value leaves the reminder unchanged. Redeploy manually to pick up a new value.

A new binding can override a Compose default such as `${TOKEN:-fallback}`. If the Stack lacks permission to use the secret, **Review bindings** appears. Restore access or select an authorized source before redeploying.

Managed [Swarm Services](/resources/swarm-services) support variable and
secret bindings delivered through environment variables. Reapply the Service to
use changed values. Citadel bindings resolve values for the Service specification;
they are separate from native Docker Secrets mounted into containers. Citadel offers environment-variable delivery only.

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

Use a secret for passwords, API keys and signing keys. The workload references
the binding name whether Citadel stores the value or reads it from a provider.

```mermaid
flowchart LR
    accTitle: Two ways to supply a database password
    accDescr: Choose an encrypted Citadel secret or an external provider as the source for POSTGRES_PASSWORD. Citadel reads the chosen value during deployment and supplies it to the database container.
    Local[Citadel secret] --> Name[POSTGRES_PASSWORD]
    Provider[External provider] --> Name
    Name -->|Deploy| Database[Database container]
```

In **Bindings**, create a secret named `POSTGRES_PASSWORD`. The table shows variable values and masks secrets.

![Stack bindings in the All view with three local keys, a masked POSTGRES_PASSWORD and an inherited DB_HOST](../../../public/screenshots/stack-bindings.png)
![Stack bindings in the All view with three local keys, a masked POSTGRES_PASSWORD and an inherited DB_HOST](../../../public/screenshots/stack-bindings-dark.png)

Your compose file references the secret key:

```yaml
services:
  db:
    image: postgres:16
    environment:
      POSTGRES_PASSWORD: ${POSTGRES_PASSWORD}
```

At deploy time, Citadel resolves `POSTGRES_PASSWORD` from its configured source. Citadel masks secret metadata and redacts resolved values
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

When the editor finds a source for `TAG`, it highlights just the name in `${TAG:-latest}` and `${TAG-latest}`. The fallback stays plain. If Compose uses the default because no source was found, the expression stays plain too. Alternative expressions such as `${TAG:+suffix}` remain unhighlighted. Use `$$` to escape a dollar sign in Compose.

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

![Private env/api.env with Compose interpolation off, DB_HOST linked to a global variable and POSTGRES_PASSWORD mapped to DB_PASSWORD](../../../public/screenshots/private-env.png)
![Private env/api.env with Compose interpolation off, DB_HOST linked to a global variable and POSTGRES_PASSWORD mapped to DB_PASSWORD](../../../public/screenshots/private-env-dark.png)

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
- Saving records the template and its source choices. A full Apply reads current values, including rotated secrets. A Stack rollback uses the selected revision's choices with current Binding values. A literal password in that revision would instead restore the old password. New Bindings never take over unlinked expressions automatically.
- If a source disappears, changes kind, loses access, is recreated or is shadowed, Apply stops. Open the file, review the source, then choose **Confirm source** for the replacement or **Unlink**. Save and apply again.

Opening or downloading a private file returns the saved template with its placeholders intact. Committed Git files, external Docker Configs, arbitrary mounts and the generated Bindings file are outside this editor's substitution rules. For Deployments and independent Swarm Services, see [Load an environment file](#load-an-environment-file).

## Git Stack Env Files

Git stacks can use repository env files through the stack form's `Compose Env Files` field.

Use this for env files that are part of the Git source, such as `.env`, `compose.env`, or monorepo-specific env files committed beside the compose files. Citadel reads those files from the same resolved Git snapshot as the compose files, so the release records which env file paths were used.

For Compose interpolation, later sources take precedence when they define the same key.

1. Repository env files selected in **Compose Env Files**.
2. [Private attachments](/resources/stacks/git#private-environment-files) with **Compose interpolation** on.
3. Citadel bindings for referenced keys. A Stack binding takes precedence over an inherited global binding.

## Vault and OpenBao KV v2

For a complete example, [use a KV v2 secret in a Stack](/guides/vault), rotate it and pin a previous version.

1. Open **Configuration → Credentials → Add Credential**. Choose **Secret Provider**. Name the credential `production-vault`, enter the base URL and mount path, then provide the Vault token. See [Credentials](/resources/credentials).
2. In **Bindings**, select **Add Binding → Secret**. Choose **Vault / OpenBao · production-vault** under **Source**. You can also connect a provider here. Saving that credential and then cancelling the binding leaves the credential available.
3. For a record at `secret/databases/postgres` on mount `secret`, enter `databases/postgres` as the path and `PASSWORD` as the key. Leave **Version** blank to read the latest value on each full deployment, or enter a positive version to pin it.
4. Change **Binding name** from `PASSWORD` to `POSTGRES_PASSWORD`. Select **Test access** to check the selected field without displaying its value. Save the binding and use `${POSTGRES_PASSWORD}` in your workload.

Opening Bindings does not contact the provider. Citadel resolves the value during execution. Unavailable references block deployment. Citadel allows up to 90 seconds to resolve a batch of secrets. A shorter operation timeout takes precedence. Rotating a remote value does not automatically redeploy workloads.

## SOPS environment files

For a Stack, [Deployment](/resources/deployments#encrypted-environment-file-sops) or [Swarm Service](/resources/swarm-services#encrypted-environment-file-sops) with a SOPS-encrypted dotenv file, connect one age credential
under **Bindings → Add Binding → Encrypted environment file (SOPS)**.
One binding covers all selected encrypted files. Follow the
[SOPS guide](/guides/sops) to try it with two variables.

## Infisical and Doppler

To test a secret in a running container and verify rotation, follow [Use Infisical secrets in a Deployment](/guides/infisical) or [Use Doppler secrets in a Stack](/guides/doppler).

1. Save a [Secret Provider credential](/resources/credentials) named `payments-prod`.
2. Open **Bindings → Add Binding → Secret**. Select the credential under **Source**. For Infisical, set **Folder** to `/api` or keep `/` for the root. Doppler uses the credential’s config. Enter the exact **Secret key** `PRIMARY_DB_URL` and change the suggested **Binding name** to `DATABASE_URL`.
3. Choose **Test access**, save the binding and use `${DATABASE_URL}` in your workload. Deploy to read the current value. Privileged runtime users can inspect environment values.

Infisical reads shared secrets by name through the v4 API. Imports are disabled. Infisical expands references within values, so restrict the machine identity’s access to referenced secrets as well. Doppler returns computed values. Citadel checks the managed project and config identifiers on each filtered read. It leaves literal placeholders unchanged. Missing identifiers or a different scope fail the read.

A failed lookup stops the apply. A shadowed global binding, Compose default or previous value cannot substitute for the failed secret. A returned empty string is valid. Separate reads can observe different points in time during rotation. Each response is limited to 1 MiB and a batch to 16 MiB of resolved external values. Rollback reads the provider again. Keep an independent recovery copy of Restic passwords for active and archived repositories. Rotating a remote password can make a backup inaccessible even when the reference is unchanged.

## Review bindings and saved secrets

Open **Configuration → Bindings**. Viewer and Operator can read global variable
values and secret metadata. Store sensitive values as secrets. See
[Global Bindings permissions](/guides/access-control#global-bindings).

Use **Status** to find the rows you need.

- **Bound** shows variables and secrets with a global binding. Workloads inherit the binding unless they override it.
- **Saved** shows reusable secrets without a global binding. They may still have direct consumers. Select **Use in binding** to create a global binding for one.
- **Unassigned** shows administrators secrets without a grant. These rows only offer **Delete secret**.

Renaming a binding keeps its saved secret’s original name. When selecting a secret in Bindings, a Build Project or a Backup Repository, check the source and scope. If two labels match, Citadel adds part of the secret ID to distinguish them.

Select the button under **Usage** to see which workloads last applied a global
binding and which resources reference a secret directly. Select a resource to
open it. For shared secrets, each resource counts once across all bindings.

The list excludes archived builds, archived backup repositories and resources
you cannot inspect. **None visible** can still mean another resource uses the secret.

Citadel removes an inline secret after its last binding and consumer grant are gone. If another workload explicitly selected that secret, it keeps access until it removes its last reference. Deleting a workload also removes its grants. Independently saved secrets remain available within their granted scopes. Citadel checks for remaining references before deleting a saved secret.

When you choose **Restore inherited value**, compare the current and inherited sources before confirming. The change takes effect on the next deployment. If the source details are out of date, select **Refresh sources**. If either binding changed, reopen the dialog and review both sources again. When importing an environment key via the Deployment or Swarm Service API, pass the inherited entry’s current `revision` as `inheritedRevision` to confirm an override.

## Delivery Mode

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

If a backup repository uses a secret, Citadel protects its saved value or external reference even after the repository is archived. For Vault and OpenBao, this also prevents changing the credential’s endpoint or mount. You can still rotate the access token. Keep the repository password available for restores. To rotate S3 credentials, create new secrets and [update the repository](/resources/backups#edit-a-repository).

To change one workload binding, open **Bindings** and select **Edit** from its row menu.
If you can use the provider, the dialog shows the saved credential and reference.
For a shared reference, select **Change for this binding** to edit the fields.
Use **Test access** to check the new reference, then save and redeploy.
Other bindings keep their original secret. Renaming a binding or saving an
unchanged reference keeps it linked to the same saved secret.

For a local **Citadel encrypted secret**, leave the value blank to keep it or
enter a replacement. Choose **Existing secret** to link a different saved secret.

To rotate a shared Citadel secret, open its row menu in **Configuration → Bindings** and choose **Replace value**. Enter the new value and select **Replace for all**. The change applies to every consumer, including resources you cannot see. Redeploy affected workloads to pick up the new value.

For an external secret, update its value in the provider. An unpinned reference
uses the latest version at the next apply; a reference with **Version** set
continues using that version until you edit it. Test the reference after changing
its provider, path, key, or version.

To change a shared reference, open the row menu in **Configuration → Bindings** and select **Edit reference**. Review the impact on all consumers before confirming. Deploy the
affected workloads, verify their authenticated operations, then revoke the old
credential at the external service when no consumer needs it. Follow the
application's own password-rotation procedure: changing an environment variable
does not necessarily change an existing database user's password.

When editing an external secret through the API, send its `revision` as `expected` and set `confirmImpact` to `true`. A name-only edit preserves the source. To change it, send the complete `reference` with `method`, `credentialId`, `externalKey` and the applicable path and Vault version. Switching providers affects every consumer. If the secret or its credential changed, reload the reference and review it before retrying.

Stack rollback resolves secret references again. Keep a separate recovery plan
for credentials; an older release does not restore an old secret value.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| Missing or unresolved binding | Runtime key spelling, resource/global scope, and whether the workload references that key. |
| A changed value is not in a running container | Save the binding and reapply the consuming workload; saving alone does not update it. |
| External secret fails to resolve | Provider connectivity, token access to the exact KV v2 path, key name, and pinned version. Test the reference as well as the provider. |
| Local secrets fail after recovery | Restore the original encryption key; generating another key cannot decrypt the database's existing values. |

## Scope And Overrides

A Stack with a local `APP_ENV=staging` uses `staging` even if the global
value is `production`. For a secret defined globally, Citadel checks for
a local override before reading the value.

```mermaid
flowchart LR
    accTitle: Which secret does a workload use?
    accDescr: When a global secret exists, Citadel reads it only if the workload has no local override. A failed read of the local secret blocks deployment without retrying the global secret.
    Key{Local override?} -->|No| Global[Read global<br/>secret]
    Key -->|Yes| Local[Read local<br/>secret]
    Local -->|Success| Use[Use value]
    Local -->|Failure| Stop[Block<br/>deployment]
```

If a local secret fails to resolve, deployment stops. To use the global
secret again, explicitly [restore the inherited value](#where-to-configure-them).

## Where To Configure Them

Use **Configuration → Bindings** for reusable values shared by multiple resources.

For local values and overrides, open **Bindings** on a Stack, Deployment or managed Swarm Service.

The **Bindings** tab opens on **Local**. Choose **Inherited** to see global bindings that this workload has not overridden, or **All** to see the effective bindings. The counts show how many bindings each view contains. If you have access, **Global Bindings** opens the shared list.

Open the **⋯** menu on an inherited binding and choose **Override** to supply a local value. To return to the global source, open the same menu on the override, choose **Restore inherited value** and confirm. Names are case-insensitive.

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

Only `LOG_LEVEL` appears under **Variable references**. The first three values go directly to the application. Saving records the text in the workload configuration and leaves your bindings unchanged.

If `LOG_LEVEL` is **Missing**, you can still save. Open **Bindings**, add a variable named `LOG_LEVEL` with the value `debug`, then deploy or apply. The application receives `LOG_LEVEL=debug`. An unresolved reference stops the operation before Citadel replaces the container or updates the Service.

**Keep passwords and tokens in Bindings.** Literal values are visible to readers of the configuration and may appear in browser drafts. Replace credentials with references such as `DB_PASSWORD=${DB_PASSWORD}` before loading the file.

- Choose a UTF-8 file up to 256 KiB with one `KEY=value` assignment per line and unique keys. Blank lines and lines beginning with `#` stay in the editor and are skipped at runtime.
- Everything after the first `=` is value text, including quotes, spaces and inline `#` characters. Use `EMPTY=` for an empty value. Citadel does not run shell commands or expand earlier assignments.
- `${NAME}` uses the exact spelling of the effective binding. A workload binding named `HOST` takes precedence over a global `host`, so use `${HOST}` in that case. Existing bare keys still match without regard to case.
- Use `$${NAME}` to pass the literal text `${NAME}`. Citadel expands references once, leaving any placeholders inside the binding value intact.

Stacks retain private env files as encrypted revisions. Reading metadata requires Stack binding read access. Changes require binding write access. Opening or downloading stored text also requires **Reveal private env files**. A writer can replace a masked file without revealing the previous text. Applications that receive these values can read them.
