---
title: "Control-plane recovery"
description: "Back up and recover the Citadel database, keys, and control-plane state."
---

Citadel workload backups and recovery of Citadel itself are separate
operations. A complete Citadel control-plane backup contains:

- a PostgreSQL logical dump created with `pg_dump --format=custom`;
- the JWT signing key;
- the local secret-encryption key;
- the 32-byte Core-to-Agent signing root (derives the Ed25519 and ML-DSA-44 keys);
- a manifest listing any keys that must instead be recovered from external
  configuration.

The database alone is not a usable control-plane backup. Losing the
secret-encryption key makes stored local secrets, provider credentials, webhook
secrets and alert channel URLs unreadable. Losing the Core signing root prevents existing regular Agents
from trusting Core requests.

For an upgrade, create and export a bundle before replacing Core. For a lost or
unusable installation, start with [Required Inputs](#required-inputs), then
[export the bundle](#export-a-recovery-bundle) and restore it offline.

This procedure restores Citadel's management state. It does not restore Docker
workload volumes, application databases, or the hosts themselves. Protect those
separately with [workload backups](/resources/backups).

System backups and update checkpoints require PostgreSQL 19.x and PG19 client
tools. Recovery bundle format 2 records the source server and dump tool versions.
Restore checks the archive against both, verifies the destination major and
rejects older bundles before writing to PostgreSQL.

## System containers

On the local Docker Platform, Citadel marks its Core and PostgreSQL containers
as **System**. On remote Platforms, generated regular Agent and Platform Edge
Agent installation commands apply the same classification to the container
that maintains the Platform connection. System containers remain visible so
operators can inspect their state, resource usage, logs, and configuration
under the normal Platform permissions. They are also included in Platform
container totals and usage statistics.

Citadel does not expose start, stop, pause, resume, restart, or delete controls
for System containers. This prevents a bulk action or direct API request from
disabling the control plane or remote connection that must report and recover
the operation. Manage local Core and PostgreSQL containers from the Docker host
with the Compose files used to install Citadel. Include the same project option
and all proxy, TLS, and Edge overlays in each command.

| Task | Command |
| --- | --- |
| Inspect the installation | `docker compose ps` |
| Restart Core with its current settings | `docker compose restart server` |
| Pause the installation for maintenance | `docker compose stop` |
| Resume the same containers | `docker compose start` |

**Removing the containers interrupts access and can invalidate update registration.**
Use `docker compose down` only for an intentional [uninstall](/operations/uninstallation).

Manage regular and Edge Agent containers on their remote hosts using the
original deployment settings. Restart only the affected container, for example
`docker restart citadel-agent` or `docker restart edge-agent`. Restrict access
to the Docker host even when Citadel marks containers as System.

## Current availability

Citadel creates complete control-plane backup bundles from the **Citadel
system** source in the backup-policy UI. Each restic snapshot contains a
PostgreSQL custom-format dump, a recovery manifest, checksums, and every
required file-backed recovery key.

The Core executable includes an offline `restore-system` command. It validates
the bundle inventory and checksums before restoring PostgreSQL in one transaction.
It requires the original secret-encryption key and explicit confirmation. It
does not copy recovery keys into the data volume; the procedure below does that
first. Test recovery before relying on it in production.

## Required inputs

For the default file-backed configuration, preserve these paths from the
`/app/data` volume:

```text
jwtsecret
secret-encryption-key
agent/signing-key
```

If `CITADEL_JWT_KEY` or `CITADEL_SECRETS_ENCRYPTION_KEY` is supplied by a secret manager or
environment configuration, preserve that external value through the same
secure system. It will not exist as a file in `/app/data`.

Also retain:

- the exact Citadel image tag or digest;
- the PostgreSQL image reference used by the installation;
- the Compose file and non-secret configuration;
- PostgreSQL connection settings;
- the password for every restic repository, stored outside Citadel;
- externally managed OIDC, Vault, S3, registry, and Git credentials.

Do not include Git caches, stack workspaces, scripts working directories,
logs, or backup staging folders. Citadel rebuilds those from database state and
the original external systems.

## Create a backup

1. Create or select a Core filesystem or S3-compatible backup repository.
2. Store its restic password, repository location, and any storage credentials
   outside Citadel as part of the recovery plan. A repository on the same host
   needs an independently recoverable copy if that host is lost.
3. As an administrator, create a backup policy and select **Citadel system**
   under **Source → Back up**.
4. Select **Run** and wait for the run to succeed.
5. Record the backup run ID, snapshot ID, and Core image reference. Export the
   bundle below to verify that you can retrieve it without signing into Citadel.

Citadel runs `pg_dump --format=custom --no-owner --no-privileges` without
putting the database password in process arguments. It stages the dump and
recovery assets in a private directory, sends that directory to restic, and
deletes the plaintext staging directory before completing the run.

The official Citadel Core image includes the PostgreSQL client. Native
installations and custom images require PG19 `pg_dump` and `pg_restore`. Set
`CITADEL_PG_DUMP_PATH` and `CITADEL_PG_RESTORE_PATH` to select their executables.

The recovery bundle directory contains:

```text
manifest.json
checksums.json
database/citadel.dump
recovery/jwtsecret
recovery/secret-encryption-key
recovery/agent/signing-key
```

Keys supplied through `CITADEL_JWT_KEY` or `CITADEL_SECRETS_ENCRYPTION_KEY` are listed in
`manifest.json` under `requiredExternalConfiguration` and are not copied into
the bundle. Recover their original values from your secret manager.

## Export a recovery bundle

Install restic on the recovery host. Configure `RESTIC_REPOSITORY` and its
password through `RESTIC_PASSWORD` or `RESTIC_PASSWORD_FILE`, using the same
repository settings as Citadel. For S3, also supply the original AWS credentials
and any required session token. Load credentials securely; do not put their
literal values in shell history.

The commands below use Bash on a Linux Docker host. Find the snapshot by its
backup-run tag, then list its contents:

```bash
run_id="<backup-run-id>"
backup="$PWD/citadel-recovery-$run_id"
umask 077
restic snapshots --tag "backup-run:$run_id"

snapshot_id="<snapshot-id-from-the-list>"
restic ls "$snapshot_id"
```

Find the directory containing `manifest.json`, `checksums.json`, `database/`,
and `recovery/`. Set `bundle_path` to that directory's full path **inside the
snapshot**, then restore just that directory:

```bash
bundle_path="/<bundle-directory-from-restic-ls>"
restic restore "${snapshot_id}:${bundle_path}" --target "$backup"
ls -la "$backup"
```

Citadel backs up an absolute staging path. Restoring the whole snapshot keeps
those parent directories, so the manifest would not be directly under
`$backup`. Restic's [subfolder restore syntax](https://restic.readthedocs.io/en/stable/050_restore.html)
places the bundle's contents directly in the target directory.

Keep the export private: it can contain keys that decrypt stored secrets and
authenticate Core to Agents. The offline command below verifies every checksum
before modifying PostgreSQL.

## Rotate the field encryption key

Use this offline procedure for a planned change of the 32-byte key that protects
database fields. It requires the current `cit_secret_v2` format. It cannot convert
plaintext or earlier envelopes. Keep the current key. Rotation requires it and cannot recover
data if it is lost. After a compromise, also revoke exposed provider credentials
and replace affected secrets and MFA factors.

1. Export a fresh recovery bundle and securely retain the matching key. Keep
   each older backup or checkpoint paired with its own key.
2. Finish any managed update. Stop Core and all other database writers. Leave
   PostgreSQL running. Allow space for a transaction that rewrites all protected
   fields, including retained Stack revisions, and the resulting PostgreSQL WAL.
3. Generate a new random key in a private directory outside the installation.
   Preserve both keys until you have tested the result. For the standard Compose
   installation, run the following from the directory containing the Compose file.

```bash
docker compose stop server
umask 077
keydir=$(mktemp -d "$HOME/citadel-rotation.XXXXXXXX")
openssl rand -base64 32 > "$keydir/new-key"
docker compose run --rm --no-deps --user 0 \
  --entrypoint /app/citadel-server \
  --volume "$keydir/new-key:/run/citadel-new-key:ro" server \
  rotate-encryption-key --new-key-file /run/citadel-new-key
```

The command reads the current key from `CITADEL_SECRETS_ENCRYPTION_KEY` or
`secret-encryption-key` in the data root. It takes the Core lease and locks
the affected tables against writes. If a writer already holds a conflicting
lock, stop that writer and retry. Core checks the migration journal and
verifies the re-encrypted fields before committing. The key identifier in the success message is public.
The command leaves the configured key source unchanged. MFA recovery codes
remain valid because Core re-encrypts the same recovery seed. Reopen any
Deployment or Swarm Service adoption previews made before the change.

**Wait for successful verification before replacing the configured key.**
If the command loses its connection during commit, leave Core stopped and
repeat the command with the same two keys. It verifies an already completed
rotation without rewriting it. If verification fails, preserve both keys and
the database for diagnosis.

4. Install the new key in the same source, then recreate the server container.
   For an environment override, update the deployment secret that supplies
   `CITADEL_SECRETS_ENCRYPTION_KEY`. For the default file-backed setup only,
   replace the file atomically in the data volume.

```bash
docker compose run --rm --no-deps --user 0 --entrypoint sh \
  --volume "$keydir/new-key:/run/citadel-new-key:ro" server -ec '
    umask 077
    tmp=$(mktemp /app/data/.secret-encryption-key.XXXXXXXX)
    cat /run/citadel-new-key > "$tmp"
    chown 65532:0 "$tmp"
    mv "$tmp" /app/data/secret-encryption-key
  '
```

5. Run `docker compose up -d --no-deps --force-recreate --wait server`.
   Confirm sign-in and access to a protected resource. Export and rehearse a
   fresh backup with the new key. Keep keys in secure storage outside the host
   and remove the temporary copy once it is safely backed up.

## Restore into a clean environment

Use an empty PostgreSQL database and an empty Citadel data volume. The restore
command can replace existing database objects; the confirmation flag is not a
check that the target is empty. An existing partitioned Citadel schema can also cause
PostgreSQL to reject the restore when it encounters an inherited constraint. In
that case the transaction rolls back. Retry with a new empty database.

These steps assume the supplied published-image Compose file, with PostgreSQL
at `PG_HOST=pg_db` and project-scoped volumes. A different project name does
not isolate an external database or explicitly shared volumes. If you changed
those settings, configure separate recovery storage before continuing.

Check for a `CITADEL_DATABASE_URL` override in the copied environment: it takes precedence over `PG_HOST` and the other `PG_*`
settings. Remove it to use the example's new `pg_db`, or point it explicitly
at an empty recovery database. Likewise, the commands below assume the default
data path `/app/data`; adapt them if you use `CITADEL_DATA_ROOT`. For an external
database, [verify the recovery server's certificate](/reference/environment-variables#verify-an-external-postgresql-server)
and mount the required CA and client files in the recovery container before import.

Include the appropriate proxy, TLS, and Edge overlays in every Compose command
below, for both the original and recovery installations.

1. Prepare a separate recovery installation directory with copies of your
   Compose file and private `.env`. Pin `CITADEL_IMAGE` to the exact image
   recorded when the backup was created; compare it with `coreVersion` in
   `manifest.json`. Do not use a moving `latest` tag for recovery. Preserve
   the original external keys listed in `requiredExternalConfiguration`,
   and copy all installation overlays and their referenced files, including proxy
   configuration and TLS certificates. Keep recovery storage separate as described
   above. If the recovery stack includes a proxy, resolve any host-port or static
   network-address conflicts with the original proxy before starting it.

   In the **recovery copy only**, follow [manual update setup](/operations/upgrade-and-rollback#manual-updates)
   to omit the update-state variable and bind mount before starting any services.
   Keep the original installation's registration, journals and checkpoints intact.
   A restored database is already initialized. Automatic setup refuses an empty
   directory, and the original registration belongs to a different project and
   containers. Either can leave Core in maintenance. This procedure assumes a
   completed backup. For an unfinished in-app update, use
   [checkpoint recovery](/operations/upgrade-and-rollback#recover-an-in-app-update-checkpoint).

2. From the **original installation directory**, stop Core. Stop every other
   Core instance that uses that database too:

```bash
docker compose stop server
```

3. From the **recovery installation directory**, set the absolute export path
   and choose a project name that has never been used. Check for existing volumes:

```bash
backup="/absolute/path/to/citadel-recovery-<backup-run-id>"
recovery_project="citadel-recovery"
docker volume ls --filter "label=com.docker.compose.project=$recovery_project"
```

If the list contains any volumes, choose another project name. Keep the original
volumes intact. Start only the new PostgreSQL instance and wait for it to be healthy:

```bash
docker compose -p "$recovery_project" up -d --wait pg_db
```

4. Copy the recovery keys into the new data volume, give them to the Core
   runtime user, and run the offline restore. This one-off container runs the
   restore command, not the Core server:

```bash
docker compose -p "$recovery_project" run --rm --no-deps \
  --user 0 --entrypoint sh \
  --volume "$backup:/bundle:ro" server -ec '
    umask 077
    cp -R /bundle/recovery/. /app/data/
    chown -R 65532:0 /app/data
    chmod -R go-rwx /app/data
    exec /app/citadel-server restore-system \
      --bundle /bundle --confirm-instance-replacement
  '
```

The command reads the original file-backed encryption key from `/app/data`,
or the original `CITADEL_SECRETS_ENCRYPTION_KEY` from the container environment.
It checks the key's encoding and length before import and never generates a
replacement. Unlike [update checkpoint recovery](/operations/upgrade-and-rollback#recover-an-in-app-update-checkpoint),
`restore-system` does not test the key against the restored records. A different
key of the correct length can pass this check and leave encrypted data unreadable.
Wait for `Citadel system recovery bundle restored successfully.`
before continuing.

### Start the recovered installation

Before starting Core, confirm the recovery project uses the recorded source
image, the restored database and keys, and [manual updates](/operations/upgrade-and-rollback#manual-updates).
Keep the original Core stopped. In the recovery directory, use the new
`recovery_project` name and include all required overlays. Start the recovered
services, including the proxy if configured, and inspect startup.

```bash
docker compose -p "$recovery_project" up -d --wait
docker compose -p "$recovery_project" ps
docker compose -p "$recovery_project" logs --tail=100 server
```

Check **`/ready`** on the recovered Core address before signing in. For the
default local HTTP port, run the following command on the recovery host.

```bash
curl --fail --show-error http://localhost:18000/ready
```

Use the configured HTTPS address and trusted certificate for TLS. If readiness
returns 503, stop here. A successful `/health` check can still mean maintenance.
Inspect the logs and preserve the database and all update evidence.
Starting Core also starts workers and schedules. Review restored script settings.

Confirm that:

- an administrator can sign in;
- the instance and license state are unchanged;
- users, teams, roles, and resource access remain correct;
- a saved credential can be decrypted and used against a safe test destination;
- an authorized operator can open a file from the current Stack release and
  inspect any saved binding references without deploying the Stack;
- platforms, stacks, releases, Git repositories, backup history, activity, and
  schedules are present;
- Agents reconnect without re-enrollment;
- a new harmless operation, such as creating and deleting a tag, succeeds.

Compare current workloads with the restored configuration before running a
deployment or automatic reconciliation. Changes made after the snapshot are
absent from Citadel's recovered history, even if they are still running on Docker.

Check **Administration → Updates**. The recovered installation uses manual
updates until registration succeeds. For an eligible layout, follow
[Enable in-app updates](/operations/upgrade-and-rollback#enable-in-app-updates)
using the recovery directory, new project name, ordered Compose files and a new
private state directory outside the installation. Run initial registration without `--refresh`. Verify readiness again after the utility restarts Core and
select **Check now**. Keep the original evidence separate.

## Rehearse recovery

Use a separate test host with its own Docker engine, database, data volume, and
private access URL. Before starting the recovered Core, isolate it from
production Agents, external service APIs, and notification destinations. The
restored database contains real credentials, schedules, and resource addresses;
changing the Compose project name alone does not isolate those connections.

Use the export and offline restore steps above against that test installation.
Keep production Core running only when the test environment is isolated in this
way. Verify sign-in, resource records, and a harmless write. Expect production
Agents to remain disconnected in the drill; test those connections only during
a controlled recovery or against separate test Agents.

Record the snapshot, image versions, required external keys, and time taken to
recover. An offline restore success validates the bundle and database import;
sign-in and functional checks establish whether the recovered instance is usable.

## Failure rules

Do not start Core when:

- bundle validation or the restore command fails;
- the target database or data volume was not empty before this procedure;
- `secret-encryption-key` is missing and no external
  `CITADEL_SECRETS_ENCRYPTION_KEY` is available;
- `jwtsecret` is missing and no external `CITADEL_JWT_KEY` is available;
- `agent/signing-key` is missing.

Keep the failed target isolated, correct the recovery inputs, and repeat the
procedure with a new empty target. Preserve the original installation and backup.
