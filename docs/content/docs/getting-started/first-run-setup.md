---
title: "First-run setup"
description: "Complete Citadel setup and create the initial administrator."
---

Citadel does not ship with a default administrator username or password.

If you created an administrator in the [Quick start](/getting-started/quick-start),
continue to [connect a Docker host](/getting-started/first-platform).
For an automated installation, configure [unattended setup](#unattended-setup)
before starting Citadel.

## Interactive setup

1. Open [http://localhost:18000](http://localhost:18000) on the Docker host or use the HTTPS address you configured. A new installation redirects to `/setup`.
2. Fill in **Username** and **Email address**.
3. Enter a unique **Password** (15 to 128 characters by default) and repeat it in **Confirm password**. Store it in a password manager.
4. Select **Create administrator**. If prompted, complete [two-factor authentication](/guides/two-factor-authentication).

Citadel signs you in with the built-in Admin role. Setup closes after the
first administrator is created. You can now [connect a Docker host](/getting-started/first-platform).

On native Linux, the supplied Compose installation registers in-app updates after
setup. Check **Administration → Updates** for the registration status. If it
fails, see [update setup](/operations/upgrade-and-rollback#enable-in-app-updates).
With Docker Desktop, use [manual updates](/operations/upgrade-and-rollback#before-an-upgrade).

[Release checks](/getting-started/configuration#allow-update-checks) are enabled
by default and never install an update.

### Configure password length

Set the minimum password length in your Docker Compose `.env` file:

```dotenv
CITADEL_PASSWORDS_MINIMUM_LENGTH=15
```

The minimum defaults to **15** and accepts values from **8 to 128**. The maximum
password length remains **128** characters. After changing `.env`, run
`docker compose up -d --wait` from your installation directory, including all proxy,
TLS, and Edge overlays used by your installation, then reload the setup page.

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

See [Two-factor authentication](/guides/two-factor-authentication) for enrollment and recovery-code
instructions.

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

In the installation directory, create `secrets/citadel-admin-password` as a
regular UTF-8 file. Restrict access to the account running Citadel. Use one
password that meets the configured length requirement. The file may end with
a single newline and must be at most 1 KiB. Symlinks are rejected.

In `docker-compose.yml`, append the last line below to the existing
`services.server.volumes` list. Keep the existing mounts.

```yaml
services:
  server:
    volumes:
      - ./secrets/citadel-admin-password:/run/secrets/citadel-admin-password:ro
```

The absolute path in `CITADEL_BOOTSTRAP_ADMIN_PASSWORD_FILE` must match the
mount inside the container. Start Citadel with the
[local Compose command](/getting-started/quick-start#manual) or the
[HTTPS instructions](/getting-started/install#start-with-https).

If only some bootstrap options are configured, Citadel refuses to start. If
setup is already complete, Citadel ignores the bootstrap options and does not
read the file.

After the first successful start:

1. Confirm that the administrator can sign in.
2. Remove the three bootstrap settings from `.env` and the password-file mount from `docker-compose.yml`.
3. [Apply the changes](/getting-started/configuration#apply-a-setting-change) and check that the server is healthy.
4. Remove the local password file.

## Recovery

Clearing browser cookies, deleting sessions, or restarting Citadel does not
reopen first-run setup. The setup endpoint is not a password-recovery feature.

Use another administrator account to restore access. Directly deleting or
editing the setup-state database row is unsupported.

Development builds can have incompatible database baselines. Preserve a matched
database-and-keys backup before changing builds or rebuilding an installation;
deleting the database is not a password-recovery procedure.
