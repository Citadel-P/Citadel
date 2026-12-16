---
title: "First-run setup"
description: "Complete Citadel setup and create the initial administrator."
---

Citadel does not ship with a default administrator username or password.

If you created an administrator in the [Quick start](/getting-started/quick-start),
continue to [connect a Docker host](/getting-started/first-platform).
For an automated installation, configure [unattended setup](#unattended-setup)
before starting Citadel. If you already started with a bootstrap password,
[sign in and remove the bootstrap file](#remove-the-bootstrap-file).

## Interactive setup

1. On the Docker host, open [http://localhost:18000](http://localhost:18000) or use your configured port. If you set `CITADEL_PUBLIC_URL`, open that exact address. A new interactive installation redirects to `/setup`.
2. Fill in **Username** and **Email address**.
3. Enter a unique **Password** (15 to 128 characters by default) and repeat it in **Confirm password**. Store it in a password manager.
4. Select **Create administrator**. If prompted, complete [two-factor authentication](/guides/two-factor-authentication).

Citadel signs you in with the built-in Admin role. Setup closes after the
first administrator is created. You can now [connect a Docker host](/getting-started/first-platform).

For a [supported installation](/getting-started/install#automatic-update-setup),
check **Administration → Updates** after setup. If automatic registration
fails, see [setup recovery](/operations/upgrade-and-rollback#interrupted-update-setup).
Docker Desktop and unsupported layouts require [manual updates](/operations/upgrade-and-rollback#manual-updates).

[Release checks](/getting-started/configuration#allow-update-checks) are enabled
by default and never install an update.

### Configure password length

Set the minimum password length in your Docker Compose `.env` file:

```dotenv
CITADEL_PASSWORDS_MINIMUM_LENGTH=15
```

The minimum defaults to **15** and accepts values from **8 to 128**. The maximum
password length remains **128** characters. If Core is already running,
[apply the setting change](/getting-started/configuration#apply-a-setting-change)
and reload the setup page.

## Two-factor authentication

Two-factor authentication is optional by default. It can be enabled later from
**Profile → Security**. Administrators can change the installation-wide policy
in **Administration → Instance → Config**; MFA changes apply on save.

To enforce a minimum policy through deployment configuration, set:

```text
CITADEL_MFA_POLICY=RequiredForAdministrators
```

The available policies are:

- `Optional`
- `RequiredForAdministrators`
- `RequiredForAllUsers`

After editing `.env` on a running installation, [apply the setting change](/getting-started/configuration#apply-a-setting-change).
See [Two-factor authentication](/guides/two-factor-authentication) for enrollment
and recovery codes.

## Unattended setup

Automated installations can initialize Citadel from a password file. The
password is not accepted directly through an environment variable.

Before the first start, add all three settings to the installation’s `.env`.
Replace the example username and email with your own.

```text
CITADEL_BOOTSTRAP_ADMIN_NAME=citadel-admin
CITADEL_BOOTSTRAP_ADMIN_EMAIL=admin@example.com
CITADEL_BOOTSTRAP_ADMIN_PASSWORD_FILE=/run/secrets/citadel-admin-password
```

The standard Core image reads the file as container UID `65532`, GID `0`.
A root-owned file with mode `0600` is unreadable to that user. The example
below uses a private host directory and gives the container group read
access to the single mounted file.

Run this in **Bash** from the installation directory. For standard rootful
Docker, use the root shell from [Linux (Manual)](/getting-started/quick-start#manual).
For [rootless Docker](/getting-started/install#rootless-docker), use the daemon
owner without `sudo`. Container GID `0` maps to the owner’s primary host group
in the standard rootless setup. Container UID `65532` maps to a subordinate
host UID, so avoid assigning host UID `65532` to the password file.

Enter one UTF-8 password that meets the configured length requirement. The
regular file must be at most 1 KiB including the optional final newline.
Symlinks are rejected. This example requires a new `secrets` directory and
reads the password without echoing it or putting it in the command history.

```bash
(
  set -e
  umask 077
  mkdir -m 700 secrets
  IFS= read -r -s -p 'Initial administrator password: ' password
  printf '\n'
  printf '%s\n' "$password" > secrets/citadel-admin-password
  chgrp "$(id -g)" secrets/citadel-admin-password
  chmod 0440 secrets/citadel-admin-password
)
```

In `docker-compose.yml`, append the last line below to the existing
`services.server.volumes` list. Keep the existing mounts.

```yaml
services:
  server:
    volumes:
      - ./secrets/citadel-admin-password:/run/secrets/citadel-admin-password:ro
```

The absolute path in `CITADEL_BOOTSTRAP_ADMIN_PASSWORD_FILE` must match the
mount inside the container. Verify that Core's user can open it without
printing the password. Include the same ordered `-f` arguments before
`run` and in all later Compose commands if you use overlays.

```bash
docker compose run --rm --no-deps --user 65532:0 --entrypoint /bin/sh server -ec '
  file=/run/secrets/citadel-admin-password
  test -f "$file" && test -s "$file" && test ! -L "$file" && : < "$file"
' && echo 'Password file readable'
```

If the check fails, stop and verify the mount and mapped group permissions
before starting. Keep the file private. Once the check succeeds, start
Citadel with the [rootful](/getting-started/quick-start#manual),
[rootless](/getting-started/install#rootless-docker) or
[HTTPS instructions](/getting-started/install#start-with-https).

If only some bootstrap options are configured, Citadel refuses to start. If
setup is already complete, Citadel ignores the bootstrap options and does not
read the file.

### Remove the bootstrap file

The temporary password mount blocks automatic update registration. On a
supported fresh install, registration stays pending until you remove it.

1. Confirm the administrator can sign in.
2. Remove all three bootstrap settings from `.env` and only the password-file mount from `docker-compose.yml`. Keep the original Compose file list, project and update state.
3. Recreate Core from the installation directory with `docker compose up -d --no-deps --pull never --wait server`, adding any original `-f` arguments before `up`. Check Core health and sign-in again.
4. Remove the local password file from `secrets`.
5. On eligible installations, [verify automatic registration](/getting-started/install#automatic-update-setup). Recreating Core retries pending setup. If it stays pending, follow [setup recovery](/operations/upgrade-and-rollback#interrupted-update-setup). A registration refresh requires an existing completed registration.

## Recovery

Clearing browser cookies, deleting sessions, or restarting Citadel does not
reopen first-run setup. The setup endpoint is not a password-recovery feature.

Use another administrator account to restore access. Directly deleting or
editing the setup-state database row is unsupported.

Development builds can have incompatible database baselines. Preserve a matched
database-and-keys backup before changing builds or rebuilding an installation;
deleting the database is not a password-recovery procedure.
