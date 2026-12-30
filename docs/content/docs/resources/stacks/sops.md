---
title: "Encrypted environment files"
description: "Connect an age credential and deploy SOPS dotenv files from Git, Host files or the Web Editor."
---

Use SOPS when you already have encrypted dotenv files. One Stack can use
multiple protected files and one [age credential](/resources/credentials#import-an-age-credential-for-sops).
The credential can contain several native age identities. You can keep
ordinary dotenv files and Stack Bindings alongside encrypted files.

For a step-by-step example, [deploy a SOPS file with the Web Editor](/guides/sops)
and verify a rotation in a running container.

## Select the source

- **Host files** on a Linux Standalone Platform — load the project as usual.
  Leave **Project environment** on **Default .env** for an encrypted `.env`,
  or choose **Selected files** and list the project files in order. A read-only
  project is sufficient. In bulk import, select **Set up SOPS** for a project
  that needs setup and continue in Add Stack. On a writable linked Stack,
  use **Files → Add file → Upload files** to add a new encrypted dotenv file.
  Reference it in the project environment or a service's `env_file` and save.
  If this is the first encrypted input, go straight to **Bindings**. Citadel
  checks the files on disk when you choose **Encrypted environment file (SOPS)**.
  You don't need to upload the file again or save the Stack a second time.
  To replace an existing encrypted file, update it on the host.
- **Git** — select the repository, branch and Compose paths. List the project
  files in **Compose Env Files**, relative to the repository root.
  Include protected paths in any custom watch rules.
- **Web Editor** — upload the encrypted dotenv document as an environment
  file under **Files**. Citadel enables **Compose interpolation** by default
  unless a service already references the upload in `env_file`. Check this
  switch if you change the YAML later. You can replace an encrypted upload
  with another encrypted copy.

A service's `env_file` is separate from project interpolation. Reference it
in the YAML and supply the file at that path. If the file exists under a
different name, choose **Supply … with SOPS** for the missing path and
enter the actual encrypted file path. For example, supply `api.env` from
`api.enc.env`. Keep the destination absent. For a Host project, reload the
selection when prompted. Citadel applies the mapping only in its private
working copy.

For an optional file such as the default Host `.env`, **Supply … with SOPS**
appears only if the Stack already uses encrypted files. To use a differently
named encrypted file for project interpolation, choose **Selected files**
and enter its path.

## Connect and verify

1. Check the setup message in **Files**. Encrypted file tabs have a
   **SOPS** badge. Create or save the Stack.
   Citadel checks file paths and usage without opening a key. A saved SOPS
   selection without a binding shows **SOPS credential required**. Deployment
   and drift repair wait for a binding.
2. Open **Bindings → Add Binding → Encrypted environment file (SOPS)**.
   Review the file names and which services use them.
3. Choose an age credential, or select **Import age key** in the credential
   menu. If SOPS is unavailable, an administrator can use **Set up SOPS**
   or [Instance → Tools](/operations/instance-settings#core-tools).
4. Citadel tests the credential against all selected files. Wait for
   **Verified**, then select **Add binding**. The test returns variable
   names and destinations. Decrypted values stay hidden.
5. Deploy the Stack when ready. Each encrypted file supplies all of its
   variables, so you only need one binding for the Stack.

Deployment logs show how many files SOPS decrypted and how many entries
they contain. A file shared by multiple services counts once. The Compose
interpolation summary counts direct bindings separately. Its project file
count includes any SOPS files used for interpolation. A service-only
`env_file` contributes to the SOPS count alone.

If the Stack has no saved encrypted files, select **Go to Config** to add
one. If the Stack already has a binding, the same menu opens it for editing
or testing. You can also use **Edit** on the **Encrypted file** row.

When **importing an existing Docker project**, choose the credential during
import. Citadel needs the resolved Compose services to check which containers
belong to the project before taking over management.

You need Stack Write, access to the source, Resource Bindings and private
environment files, plus Credential Execute and Use. Importing a new identity
also requires Credential Write.

## Manage an existing Stack

Open **Bindings** and look for an
**Encrypted file** row under **Local** or **All**. One credential covers all
encrypted files in the Stack. If you see a count next to the file name,
hover over it to see the other files.

- Open the row menu and choose **Test access** to check the current files.
  Opening the Bindings tab doesn't use the key.
- To switch keys, choose **Edit** from the row menu, select a credential and
  wait for the test to finish. Review the destinations and select **Save changes**.
- **Remove binding** disconnects the credential. Citadel keeps the encrypted
  files, their destinations and the saved credential. Running containers stay
  unchanged. You can remove the binding even when the host or Git repository
  is offline. Reconnect a credential before deploying again.
- Change paths, service references and interpolation in **Config**. Review
  changes to recipients and destinations. If the Stack needs a new binding
  after saving, connect the credential again in **Bindings**. For changes
  already on disk or in Git, use **Test access** to review the saved binding.

In the Web Editor and Host Compose editors, approved project references such
as `${DB_PASSWORD:?required}` use the same highlighting as other secrets.
Expand **Variable references** to see which SOPS file supplies each verified
key. **Checked on deploy** means Citadel hasn't confirmed the source yet. Opening
Config doesn't decrypt the file. While you edit Host YAML, highlighting
uses the last approved references for that disk revision, including names
in nested defaults such as `${MODE:-${DEFAULT_MODE}}`. Keys used only by a service's `env_file`
aren't available for Compose interpolation. A matching Citadel binding takes
precedence.

## Example

Select `defaults.env`, then `secrets.enc.env` for project interpolation.
Let the encrypted file supply `DB_PASSWORD`. Map `api.enc.env` to
`api.env` for the service.

```yaml
services:
  api:
    image: example.invalid/api:1
    env_file: ./api.env
    environment:
      DATABASE_PASSWORD: "${DB_PASSWORD:?required}"
      MODE: production
```

Replace the example image with your application's image. The service receives
`DATABASE_PASSWORD` through the explicit expression. It can receive
`API_TOKEN` from its service file. The explicit `MODE` wins over a value
in that file. Citadel supplies project Bindings after the selected project
files. Docker administrators and the application can read delivered values.

## Limits and recovery

- Use SOPS dotenv format and native age recipients. Keep full-file integrity
  protection. A partly encrypted document can contain readable portions.
  Anyone with access to the original document may see those portions.
- Use static file references and consume protected project variables only
  in service environments. Deploy hooks, image builds from Compose,
  includes and indirect file references are incompatible with this setup.
  SOPS does not protect Compose YAML, configuration files or individual Bindings.
- Git and Web Editor Stacks on Swarm follow the [native Swarm rules](/resources/stacks/swarm).
  For example, Docker Stack keeps literal quotes in service `env_file` values.
  Use `TOKEN=example` for the value `example`. Platform policies still apply.
- Edit encrypted values outside Citadel. Host and Git changes follow the
  source's normal review and deployment rules. An unreadable input, unavailable
  tool or failed integrity check blocks deployment. Citadel never installs
  software as part of a deployment.
- Save Host file edits before changing SOPS access. If you already changed
  the credential or file mappings, save or reset those settings before editing
  files. **Test access** checks the files currently on the host.
- Keep old identities available if you need to roll back. Rollback uses the
  selected release's Git revision, stored upload or captured Host files
  and the current keys in the credential recorded for that release.
  Host rollback leaves newer files and the current Host binding untouched.
  Install SOPS again if restoring on a different Core.
