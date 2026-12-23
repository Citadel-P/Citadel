---
title: "Run a Docker application with GitOps"
description: "Manage Docker releases from Git, keep database credentials in Vault and trace each deployment back to the commit that went live."
---

You run a Docker application on a VPS. The next release needs a new
container image and a matching configuration file. Today, you update
the image in Git, then sign in to the server to edit the file by hand.
Anyone looking at the commit sees only half the change.

What would it take to review both changes together, deploy them from
one commit and verify exactly which revision is running on the server?

The example uses [Linkding](https://linkding.link/installation/), a
self-hosted bookmark manager backed by PostgreSQL. The Compose file and
application settings live together in Git. At deployment, Citadel reads
the database password from Vault and records the commit it applied to
the `bookmarks` Stack. If a configuration change breaks sign-in, you can
roll back that change while keeping the bookmarks saved since then.

```mermaid
flowchart LR
    accTitle: What runs in the bookmarks Stack
    accDescr: Citadel combines compose.yml and app.json from Git, a private .env file and a database password from Vault. Linkding stores bookmarks in PostgreSQL. Only the application files volume is backed up to S3.
    Git[Git] -->|compose.yml + app.json| Stack[Citadel Stack]
    Env[Stack files] -->|.env| Stack
    Vault[Vault] -->|DB_PASSWORD| Stack
    Stack --> App[Linkding]
    App --> DB[(PostgreSQL)]
    App --> Files[(App files)]
    Files -->|Backup| S3[(S3)]
```

**Community** includes Git update alerts, manual deployment, rollback and
on-demand file backups. **Team** adds automatic deployment and scheduled
backups. The backup covers Linkding's files only. Bookmarks and accounts
live in PostgreSQL and need a separate [recovery plan](#what-the-file-backup-can-recover).

## What belongs in Git?

The repository contains two files at the root of `main`. The
[Compose file](#compose-file) defines the services, image digests, health
check and volumes. The second file, `app.json`, gives Linkding's database
connections a recognizable name and sets a five-second timeout.

```json
{
  "application_name": "bookmarks",
  "connect_timeout": 5
}
```

The Compose file mounts `app.json` read-only. Linkding reads
[database options](https://linkding.link/options/#ld_db_options) from
`LD_DB_OPTIONS`. The startup command loads the JSON before launching the
application. The [double dollar sign](https://docs.docker.com/reference/compose-file/interpolation/)
passes command substitution through Compose to the container shell.

Keeping these files together means a change to the startup command and
the settings it reads can ship in one commit. Pinning the image digests
also makes application upgrades visible in the Git diff.

Two inputs live outside the repository. The Stack owns a private `.env`
for the database destination. Vault owns the password. This lets you
reuse the same Git revision on another host with different credentials.

## The Stack and its credentials

The VPS is an **Online** Docker Standalone [Platform](/resources/platforms)
with port 9090 free. Core reaches the host through a [Direct Agent](/operations/agent).
The example uses a Citadel administrator account and a new Compose project.
[File staging](/resources/stacks/web-editor#attach-project-files) needs
Docker API 1.45 or newer, Compose volume subpath support and a local image.
On a new host, pull the Linkding image from the [Compose file](#compose-file)
before the first deployment. For the login check, you need a browser
and SSH access to the VPS or an existing HTTPS route to Linkding.

Under **Providers → Git Repositories**, you [connect the HTTPS
repository](/resources/git-repositories#git-authentication) with a read-only
credential scoped to the Git host. After the first sync, both files are
visible on `main`.

| Setting in **Stacks → Add Stack** | Value |
| --- | --- |
| Platform, name and source | The VPS, `bookmarks`, **Git** |
| Repository and branch | The synchronized repository, `main` |
| Compose Paths | `compose.yml` |
| Watch Paths | `compose.yml` and `app.json`, one per line |
| Pin Commit SHA and repository environment files | Empty |
| Auto Update | **Notify Only** |

The screenshots show the controls on sample resources. For `bookmarks`,
only `compose.yml` defines services. Both files appear in **Watch Paths**
so a change to `app.json` alone counts during an update check. Watch
paths control change detection. Citadel still stages the [full committed
tree](/resources/stacks/git#git-source-requirements). Leave **Pin Commit
SHA** empty to follow `main`.

![Git Stack source selector with the repository, branch and Compose paths](../../../public/screenshots/git-stack-source.png)
![Git Stack source selector with the repository, branch and Compose paths](../../../public/screenshots/git-stack-source-dark.png)

### Server settings

Under **Files → Add environment file**, the Stack holds a private `.env`
with **Compose interpolation** off. Keep this path out of Git so the private
file can be staged alongside `compose.yml`. Only `app` loads it through
`env_file`. The hostname `db` matches the database service in Compose.

```dotenv
LD_DB_HOST=db
LD_DB_DATABASE=linkding
LD_DB_USER=linkding
```

### One password for both services

The password stays out of Git and the private `.env`. Core connects over
HTTPS to a
[Vault or OpenBao KV v2 mount](/guides/vault) named `secret`. The
`vault-test` credential under **Configuration → Credentials** has read
access to `secret/data/citadel/database`. After saving the Stack and before
its first deployment, you add a secret in **Bindings**.

| Binding field | Value |
| --- | --- |
| Name | `DB_PASSWORD` |
| Source | **Vault / OpenBao · vault-test** |
| Secret path and key | `citadel/database`, `PASSWORD` |
| Version | Empty for the latest value |

![Stack binding for DB_PASSWORD using the PASSWORD field from Vault](../../../public/screenshots/vault-binding.png)
![Stack binding for DB_PASSWORD using the PASSWORD field from Vault](../../../public/screenshots/vault-binding-dark.png)

The binding supplies `${DB_PASSWORD}` to both services at deployment.
**Test access** checks the specific field before **Add secret** saves the
binding. The same binding name also works with [Doppler](/guides/doppler)
or [Infisical](/guides/infisical). PostgreSQL uses `POSTGRES_PASSWORD`
when initializing an empty data directory. Changing Vault alone leaves
the existing database role's password unchanged.

## A working first release

The first **Deploy** establishes a reference point. In **Config → Source
files**, the deployed SHA identifies the initial commit. In **Services**, `db`
and `app` are healthy. A shell in **Services → Terminal → app** lets you
check what the application received without printing the password.

```sh
printenv LD_DB_HOST LD_DB_DATABASE LD_DB_USER
python -m json.tool /etc/linkding/app.json
curl -fsS http://127.0.0.1:9090/health
```

The expected values are `db`, `linkding` and `linkding`, followed by the
JSON settings from `app.json` and a response containing `"status": "healthy"`.

On a fresh instance, you [create the first account](https://linkding.link/installation/#user-setup)
in the same terminal with a separate login password.

```sh
python manage.py createsuperuser --username=operator --email=operator@example.com
```

For a remote host, an SSH tunnel from the workstation makes
[the login page](http://127.0.0.1:9090/login/) available locally.

```sh
ssh -N -L 9090:127.0.0.1:9090 user@docker-host
```

A useful release check takes a few seconds. Save a bookmark for
`https://example.org/`, sign in from a private window and open it again.
That one action exercises the login form, the application and a database
read. You can repeat it after every change.

## From a push to a running release

Suppose you want database connections to appear as `bookmarks-web` in
PostgreSQL. You can review that one-line change to `application_name` in
`app.json` without touching the database login or editing the server.

```mermaid
flowchart LR
    accTitle: How a Git change reaches the bookmarks Stack
    accDescr: A signed push triggers an update check. With Notify Only, you review the change and redeploy. Auto Deploy Stack on Team can apply updates automatically.
    Push[Push to main] -->|Webhook| Check[Check Stack]
    Check -->|Notify Only| Alert[Git update alert]
    Alert --> Review[Review and redeploy]
    Check -->|Auto Deploy Stack| Auto[Automatic deployment · Team]
```

### Receiving changes from GitHub

In **Config → Webhook**, the Stack uses **GitHub**, **GitHub HMAC SHA-256**
and the branch filter `main`. GitHub sends push events as `application/json`
to the HTTPS **Listener URL** with the same secret and TLS verification
enabled. The generated secret needs to be copied before saving.

![Stack webhook configured for signed GitHub pushes to main](../../../public/screenshots/stack-webhook.png)
![Stack webhook configured for signed GitHub pushes to main](../../../public/screenshots/stack-webhook-dark.png)

Commit the change to `app.json` and push it to `main`. With **Notify Only**,
a matching signed push requests a repository sync. The **Git Update
Available - Stack** alert tells you that the Stack has a relevant change.
The running application still uses the previous settings.

If GitHub cannot reach Core, synchronize the repository manually. **Check
for updates** on the unpinned Stack can check the remote branch on demand
without deploying or sending an alert.

Before **Redeploy**, open **Config → Source files → Compare**. The diff
covers the entire repository. In this example, only the connection name
should change. If other commits could land during review, save the full
reviewed SHA in **Pin Commit SHA** first. An unpinned deployment can pick
up a newer commit.

After a full **Redeploy**, compare the deployed SHA with the reviewed
commit and run `python -m json.tool /etc/linkding/app.json` in the new
`app` container. Expect `bookmarks-web`. Once the login check passes,
this is the working release **A**. If you pinned it, review the current
branch head before clearing the pin and saving to resume branch tracking.

### Choosing when to automate

With **Team**, **Auto Deploy Stack** requires **Automated Operations** and
**Operational Guardrails**. Before enabling it, restrict who can update `main`
and review changes before merging. Both webhooks and [repository synchronizations](/resources/stacks/git#update-policy)
can trigger deployment, and changes to Compose can affect how the Stack
uses its secrets.

The images in this example are pinned by digest. Upgrading Linkding
starts with a change to `compose.yml`. You can review the new
image and any configuration changes together before they reach the VPS.

## What the file backup can recover

The library has two kinds of persistent data. In **Docker Resources**,
the `app` container mounts `bookmarks_data` at `/etc/linkding/data`.
The **Linkding files** policy copies that volume to S3. PostgreSQL keeps
users and bookmarks in `bookmarks_pgdata`.

**The file backup alone cannot recover the library.** PostgreSQL needs
its own tested backup and restore plan before you rely on this installation.
[Native application database backup and restore](https://github.com/Citadel-P/Citadel/issues/90)
is on the roadmap.

### Keeping a copy off the VPS

Citadel stores the S3 access key ID, secret key and Restic password as
[encrypted secrets](/guides/backblaze-b2#2-store-three-secrets-in-citadel).
You keep a separate copy of the Restic password. **Backups → Add Repository**
uses the [S3-compatible settings](/resources/backups#s3-compatible-repository-settings)
for a private bucket and a fresh prefix, `citadel/bookmarks`. Only a new, empty
location needs initialization. Validation confirms the repository is **Ready**.

**Linkding files** uses **Docker volume**, the actual volume mounted at
`/etc/linkding/data`, **Live** consistency and retention of 14 successful
runs. Live files can change during a run. Consistent sets of files require
a pause in writes.

![Docker volume policy with one source volume, a repository and retention of 14 runs](../../../public/screenshots/backblaze-policy.png)
![Docker volume policy with one source volume, a repository and retention of 14 runs](../../../public/screenshots/backblaze-policy-dark.png)

For a daily copy, **Team** with **Automated Operations** enables the
policy's **Schedule**. Set `0 2 * * *` in **Coordinated Universal Time**
and select an enabled **Run As** user with access to the source and
repository. A [Service Account](/guides/service-accounts) also requires
**Custom access control**. After 02:00 UTC, check **Runs** for a scheduled
run with an available snapshot. A manual run alone doesn't give an
unscheduled volume **Protected** status.

![Daily backup scheduled for 02:00 UTC](../../../public/screenshots/backup-schedule.png)
![Daily backup scheduled for 02:00 UTC](../../../public/screenshots/backup-schedule-dark.png)

If **Automated Operations** becomes unavailable, new scheduled runs pause.
You can still run the policy manually and restore existing snapshots.

### Verifying a file restore

A harmless marker file makes the backup easy to verify without opening
sensitive files. You create it in the `app` terminal before a manual run.

```sh
printf '%s\n' 'bookmarks before release B' > /etc/linkding/data/restore-check.txt
```

Select **Run** on **Linkding files**. Once **Runs** shows **Succeeded** and
**Snapshot → Available**, you record the snapshot ID and change
the live marker.

```sh
printf '%s\n' 'live copy after backup' > /etc/linkding/data/restore-check.txt
```

From that run, **Restore backup** creates a fresh volume called
`bookmarks_data_check` on the same Platform. **Overwrite existing target
volume** stays off. The restored copy remains unattached.

![Restore dialog with a separate target volume and overwrite disabled](../../../public/screenshots/backblaze-restore.png)
![Restore dialog with a separate target volume and overwrite disabled](../../../public/screenshots/backblaze-restore-dark.png)

Once **Restore runs** shows success, you use **Docker Resources
→ Volumes → Browse** to download `restore-check.txt` from each volume.

| Volume | Contents of the marker |
| --- | --- |
| `bookmarks_data_check` | `bookmarks before release B` |
| `bookmarks_data` | `live copy after backup` |

The difference shows that the snapshot preserved the older file and the
restore left the live copy alone. If both files contain the newer text,
check the snapshot time, source mount and target name.

## Day-to-day operations

Under **Configuration → Alert Rules**, a tested [notification channel](/resources/alert-rules#notification-channels)
receives **Git Update Available - Stack** and **Backup Run Failed**.
Both built-in rules can also report events for other resources.

| Question | Where to look |
| --- | --- |
| Did the push reach Citadel? | **Activities → Stack Webhook Received** records the delivery. |
| Which code is running? | **Stack Applied** records the deployment. **Source files** shows its commit alongside the synchronized branch. |
| Can I use the library? | **Services** shows container health. A fresh login and a saved bookmark check the user experience. |
| Which files could I restore today? | **Backups → Linkding files → Runs** shows the snapshot time and availability. |

## Rolling back a release

In this example, a later release, **B**, leaves both services healthy. You can still save a
bookmark in an existing session, but a private window shows no password field.
Comparing **B** with the last working commit in Git reveals a new line in
the `app` service's environment.

```yaml
LD_DISABLE_LOGIN_FORM: "True"
```

That setting [hides password sign-in](https://linkding.link/options/#ld_disable_login_form).
Keep it out of live configurations that depend on password access.
The image digests and database schema are unchanged. Restoring an older
database would lose the new bookmark and leave the faulty setting in place.

In **Releases**, **Preview Config** identifies the last working release.
Here it's **A**. Check that the commit is still available and the earlier
application can read the current database schema. After you confirm
**Rollback**, Citadel applies the earlier configuration and sets **Pin
Commit SHA** to the commit from **A**. The volumes stay in place. The
Vault binding resolves again using the current secret value.

![Git Stack release history with commit IDs, Preview Config and Rollback actions](../../../public/screenshots/stack-releases.png)
![Git Stack release history with commit IDs, Preview Config and Rollback actions](../../../public/screenshots/stack-releases-dark.png)

```mermaid
flowchart LR
    accTitle: Recover sign-in before fixing main
    accDescr: Release B breaks sign-in. Roll back to A, verify sign-in while pinned, then revert B in Git. Clear the pin and redeploy the corrected branch.
    Broken[B · Login fails] --> Pinned[Roll back to A]
    Pinned --> Verify[Test login]
    Verify --> Fix[Revert B]
    Fix --> Resume[Unpin and redeploy]
```

The password field returns. A fresh login in the private window opens the
bookmark saved during **B**. While the Stack remains pinned, you revert **B**
in Git, sync the repository and verify the corrected commit on `main`.
The restored configuration may predate the webhook, so you review
**Webhook** and **Auto Update** before clearing the pin, saving and
redeploying.
The corrected SHA and another successful login confirm the return to
branch tracking.

For the exact steps and what to do if a release is missing, see [Git Stack
rollback](/resources/stacks/git#rollback).

## Compose file

This `compose.yml` pairs with the `app.json` at the root of the repository.
The private `.env` and the Vault binding come from Citadel.

```yaml
services:
  db:
    image: postgres:19.0-alpine@sha256:6b82e2d3451fb17269ec8993e3aaad8e02f8d729c8c207a0a3cb83a3e938b6b8
    restart: unless-stopped
    security_opt: ["no-new-privileges:true"]
    environment:
      POSTGRES_DB: linkding
      POSTGRES_USER: linkding
      POSTGRES_PASSWORD: ${DB_PASSWORD}
    volumes:
      - pgdata:/var/lib/postgresql
    healthcheck:
      test: ["CMD", "pg_isready", "-h", "127.0.0.1", "-U", "linkding", "-d", "linkding"]
      interval: 5s
      timeout: 3s
      retries: 20

  app:
    image: sissbruecker/linkding:1.47.0@sha256:e35cb50e0581178f245125ffaa909c565416c94c9f22ace305a7d234a4345522
    restart: unless-stopped
    security_opt: ["no-new-privileges:true"]
    depends_on:
      db:
        condition: service_healthy
    env_file: ./.env
    environment:
      LD_DB_ENGINE: postgres
      LD_DB_PASSWORD: ${DB_PASSWORD}
    configs:
      - source: app_settings
        target: /etc/linkding/app.json
    command:
      - /bin/sh
      - -ec
      - |
        LD_DB_OPTIONS="$$(cat /etc/linkding/app.json)"
        export LD_DB_OPTIONS
        exec ./bootstrap.sh
    ports:
      - "127.0.0.1:9090:9090"
    volumes:
      - data:/etc/linkding/data

configs:
  app_settings:
    file: ./app.json

volumes:
  pgdata:
  data:
```

The image digests fix the application and database versions. PostgreSQL 19
stores its cluster under `/var/lib/postgresql`. Only Linkding publishes
a port, bound to the Docker host's loopback interface. For a live service,
plan for HTTPS access, a dedicated database role with limited privileges
and regular image updates. This isolated example uses
the database bootstrap account.
