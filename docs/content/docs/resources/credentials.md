---
title: "Credentials"
description: "Create, reuse, test and rotate Git, registry and secret provider logins and SOPS age identities."
---

Open **Configuration → Credentials** to manage logins for [Git Repositories](/resources/git-repositories), [Container Registries](/resources/registries) and secret providers, as well as age keys for [SOPS](/resources/stacks/sops).

Search by name, destination, resource type, method or ID. Combine **Tag**, **Resource type** and **Method** filters to narrow the list. On small screens, open **Filters** to see these controls.

## Create and attach a login

1. Select **Add Credential** and give the login a name that describes its purpose, such as `acme-pull` or `acme-publisher`. The optional description supports Markdown.
2. Under **Destination and access**, set **Resource type** to **Git Repository** or **Container Registry**, then choose a **Method**. Enter the destination unless Citadel supplies a fixed host.
3. Enter the login details and select **Create Credential**. You can also select **Create credential** from a Git repository or container registry form. Cancelling that form leaves the saved credential available.
4. Select the credential on each compatible resource. Grant the upstream identity only the rights that resource needs.

| Method | What to provide |
| --- | --- |
| Git access token | HTTPS origin such as `https://git.example.com` and a token |
| Git username and password | HTTP or HTTPS origin and both fields |
| SSH private key | SSH origin including any custom port, username and an unencrypted private key. Configure trusted host keys on Core. |
| Docker Hub | Enter the Docker ID of the account that created the [personal access token (PAT)](https://docs.docker.com/security/for-developers/access-tokens/). Grant read access for pulls and write access for pushes. |
| GitHub Container Registry | Enter the username of the GitHub account that created the [personal access token (classic)](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#authenticating-with-a-personal-access-token-classic). Use `read:packages` for pulls or `write:packages` for pushes. |
| Custom registry | Registry authority, username and password or compatible token |

For example, if `octocat` created the token for `ghcr.io/acme/api`, enter `octocat` as the **Login username** and set the Registry’s **Namespace** to `acme`.

Prefer HTTPS. Explicit HTTP destinations transmit credentials without encryption. Confirm the warning when creating the credential or replacing its login material. Never put secrets in a URL, name, description or tag.

The **Add Credential** page saves a draft in this browser for your account and Citadel server. After a reload, review the restored name, description, tags, method, destination and provider settings. Re-enter the login details, including any client ID, and confirm any HTTP warning again. Creating the credential or selecting **Discard draft** clears the draft. Inline creation and replacement dialogs do not save drafts.

## Import an age credential for SOPS

The [SOPS walkthrough](/guides/sops) shows how to generate a test identity,
encrypt a dotenv file and use it in a Stack.

1. Select **Add Credential**, enter a name and set **Resource type** to **Secret Provider**. Choose **SOPS (age)** under **Method**. If the method is disabled, an administrator can [install SOPS](/operations/instance-settings#core-tools) in **Administration → Instance → Tools**.
2. Paste your private age identities or select **Upload keys.txt**, then save. A credential can contain up to 32 native age identities, including classic and post-quantum keys. Comments and blank lines are allowed. The file limit is 64 KiB.
3. On the saved [Stack](/resources/stacks/sops), [Deployment](/resources/deployments#encrypted-environment-file-sops) or [Swarm Service](/resources/swarm-services#encrypted-environment-file-sops), open **Bindings → Add Binding → Encrypted environment file (SOPS)**. Choose the credential and wait for **Verified**. Review the selected file and its destinations, then select **Add binding**.

You can save the key before creating a workload. Each workload connects to it separately. Replacing a shared key affects every workload that uses it. For separate access boundaries, use separate keys and limit who can use each credential.

You can also start in **Bindings** by selecting **Import age key** in the SOPS credential menu. Cancelling the binding dialog leaves the saved credential in **Configuration → Credentials**. Browser drafts remember the method. You must re-enter the keys after a reload. Citadel never displays saved identities.

SOPS decrypts entire environment files. For individual secrets in **Bindings**, choose Vault, Infisical or Doppler.

Import requires global Credential Write. Connecting or testing requires Credential Execute and Use, plus Write and Resource Bindings on the workload. For a Deployment you also need Platform Read. For a Stack you need Reveal private env files and access to the selected source. Host files also require Manage Host Stack files. Anyone with permission to deploy the workload can use its saved binding during deployment.

Review **Linked resources** before replacing the key material. Keep the keys needed for historical releases if you plan to roll back. Citadel blocks deletion while a Stack or Deployment still references the credential.

## Connect Vault or OpenBao

For a read-only token policy and a working Stack example, see [Use Vault or OpenBao secrets in a Stack](/guides/vault).

Select **Add Credential → Resource type → Secret Provider**. Choose **Vault / OpenBao · KV v2**. Enter the base URL, including any reverse proxy prefix, the mount path (for example `secret`) and a token with read access to the required records. Configure a separate credential for each mount.

**Test connection** checks token lookup when available. A reachable server may restrict token lookup. Use **Test access** in [Bindings](/guides/variables-and-secrets) to check a particular reference. Saving does not require the server to be online.

Review **Linked resources** before changing the endpoint or mount. Other workloads may also use this credential if you don't have permission to see them. Changing the endpoint requires a new token. A mount change can reuse the token on the same endpoint.

If an active or archived backup repository uses a secret from this credential, Citadel blocks endpoint and mount changes. You can still rotate the token. Make sure the new token can read the same secrets.

## Connect Infisical or Doppler

For a complete example, [connect Infisical to a Deployment](/guides/infisical) or [connect Doppler to a Stack](/guides/doppler).

Select **Add Credential → Resource type → Secret Provider** and choose the method. You can also use **Connect secret provider** from a binding. Saving validates the settings locally, even when the provider is offline.

| Method | Destination and scope | Write-only login |
| --- | --- | --- |
| Infisical | HTTPS base URL such as `https://app.infisical.com`, `https://eu.infisical.com` or `https://example.org/infisical`, project ID and environment slug | Universal Auth client ID and client secret for a machine identity with read access to the required folders and keys |
| Doppler | Fixed `https://api.doppler.com`, project identifier and config name | Read-only Service Token for that config. Personal, CLI and service-account tokens are unsupported. |

Core appends `/api` to an Infisical base. Use a simple proxy path such as `/infisical`. Leave out the `/api` suffix, percent escapes, credentials, query strings and fragments. Use a certificate trusted by Core. Core does not follow redirects.

**Test connection** checks authentication. Infisical verifies the client ID and client secret at login. A valid login can succeed even if the project ID or environment slug is wrong. Use **Test access** on a binding to verify the project, environment, folder and key.

Testing a new login requires global Credential Write and Manage Credentials. Testing a replacement requires Write and Manage Credentials on that credential. In the replacement dialog, leave both Infisical fields empty to test the saved login, or fill in both to test a replacement. Testing the saved login requires Read and Use.

A scoped Doppler token may not support identity lookup. Use **Test access** on a [binding](/guides/variables-and-secrets) to check a specific key and its scope. Neither test saves changes or displays a value.

If Doppler reports a scope mismatch, check that **Project** and **Config** match the token's `DOPPLER_PROJECT` and `DOPPLER_CONFIG` exactly. For example, a config named `dev_local` can belong to the `dev` environment. Enter `dev_local` in **Config**. Citadel ignores the optional `DOPPLER_ENVIRONMENT` value when resolving the binding.

Use **Replace credential material** to rotate a login within the same scope. For Infisical, provide both login fields. To change the endpoint, project, environment or config, create another credential and explicitly switch the reference. Verify every consumer before retiring the old login.

## Access and delegation

Read lets you see safe metadata and the linked resources you can read. A new credential requires global Write. Attaching one requires Write on the target and Read plus Use on the credential. Choosing a new provider key also requires global Binding Write. Reusing an existing secret requires a grant for the target. An existing association can appear as **Existing credential** when you cannot inspect it.

Access to a configured resource can allow operations through its saved login. For example, someone authorized to publish through a Build can use the selected Registry's push rights. Review access to publisher Registries independently of Credential permissions.

Admin has both Use and Manage Credentials. Operator can create, edit and use credentials. Viewer can read metadata. Replacing material requires Write and Manage Credentials. Deletion requires Execute and fails while any resource still references the credential.

## Test and rotate

Open a credential and select its name or description in the header to edit it. Save each field separately, or press Escape to cancel. Changing a Git or registry destination requires a new credential.

**Config → Linked resources** counts each visible resource once. A Stack that uses two secrets appears in one row with both Citadel secret names. The copy button copies only the definition's name. Secret values remain hidden.

- Select a Stack, Deployment or Swarm Service to open its **Bindings** tab. All three show the SOPS credential in the **Encrypted file** row under **Local** and **All**. Direct bindings appear as soon as you save them. Inherited global secrets reflect the last successful apply.
- **Global bindings** opens the shared catalog and counts as one entry, including saved global secrets awaiting their first use.
- Select a Git repository, container registry, Build project or backup repository to open it. Build and backup links require Write access and exclude archived resources.

The list reflects your permissions. An empty list doesn't guarantee that the credential is unused.

A read check requires Read and Use on the credential and Write on the linked resource. Git checks remote references. Docker Hub checks login and GitHub checks package listing. Disabled and custom registries appear in the list without a read check. A successful read does not establish push access. If the login, target or your access changes during the check, reload the page and test again.

Expand the credential header to verify the resource type, method, destination and any provider-specific details. Under **Config → Authentication**, review the current revision, then choose **Replace credential material**. For Git and registries, supply the complete new login. Citadel keeps the destination and method fixed for these logins. Changing the SSH username requires a new credential. A replacement affects future operations across all linked resources, including resources you cannot see. An operation already dispatched can still use its previous login.

Verify the new login on each intended execution path before revoking the old one. If another user edited the credential, reload and review the current revision before retrying.

Core encrypts login material with the instance encryption key. Preserve that key separately from the database. Saved material cannot be viewed through Citadel. Application Bindings, backup Secrets and service account keys have separate lifecycles.
