---
title: "Back up a Docker volume to Backblaze B2"
description: "Connect a private B2 bucket, back up a Docker volume with Restic, then restore a file to a separate volume and check its contents."
---

This guide backs up a Docker volume called `app_uploads` to a private Backblaze
B2 bucket. You'll restore the snapshot to `app_uploads_check` and compare a
file without changing the original volume.

## Before you start

- Choose a local volume on an [online Docker Standalone Platform](/getting-started/first-platform).
  Pick a small, stable file in it and [download a copy](/resources/docker/volumes#browse-and-download-files)
  for comparison. The examples below use sample data.
- Use an account that can create stored secrets, repositories and policies,
  run backups and restore to the target Platform. See [backup permissions](/reference/permissions#backup-api-capabilities).
- Check that Citadel Core and the Docker host can reach the B2 endpoint over HTTPS.

Citadel reads live files while containers keep running. For a database, follow
its backup procedure first and back up the resulting dump. See
[backup consistency](/resources/backups#backup-consistency).

## 1. Create a private bucket and an application key

1. In the Backblaze console, open **B2 Cloud Storage → Buckets → Create a Bucket**.
   Choose a unique name, select **Private** and create the bucket.
2. Copy the bucket name and **Endpoint**. This example uses `example-team-backups`
   and `s3.us-west-002.backblazeb2.com`. Your endpoint may use a different region.
3. Open **Application Keys → Add a New Application Key**. Name the key
   `citadel-uploads`, restrict it to this bucket and select **Read and Write**.
   For S3 compatibility, enable **Allow List All Bucket Names**. This lets the
   key list bucket names while keeping file access limited to the selected bucket.
4. Select **Create New Key**. Save the **keyID** and **applicationKey** securely.
   Backblaze shows the application key value only once.

Use a standard application key. The B2 master key cannot authenticate through S3.
Backblaze documents the [bucket and key setup for Restic](https://www.backblaze.com/docs/cloud-storage-integrate-restic-with-backblaze-b2)
and [S3 application key permissions](https://www.backblaze.com/docs/cloud-storage-s3-compatible-app-keys).

## 2. Store three secrets in Citadel

Open **Configuration → Bindings** and select **Add Binding → Create stored secret**.
Choose **Internal encrypted** if the source selector is available. Enter a name
and value, then select **Create**. Repeat for each row in the table.

| Secret name | Value to store | Repository field |
| --- | --- | --- |
| `b2-key-id` | Backblaze **keyID** | **Access Key Secret** |
| `b2-application-key` | Backblaze **applicationKey** | **Secret Key Secret** |
| `restic-password` | A new, strong password generated for this repository | **Password Secret** |

> **Keep the Restic password outside Citadel too.** Save it in a password
> manager along with the bucket, endpoint and prefix. If you lose the only
> [repository password](https://restic.readthedocs.io/en/stable/030_preparing_a_new_repo.html),
> working B2 credentials alone cannot decrypt your snapshots.

![Create Stored Secret with the name b2-application-key and a masked example value](../../../public/screenshots/backblaze-secret.png)
![Create Stored Secret with the name b2-application-key and a masked example value](../../../public/screenshots/backblaze-secret-dark.png)

Check the **Bindings** table for all three names. Each row should show **Secret**
with a masked value. Creating a stored secret here also adds a global key with
the same name, so you can skip **Add secret key**. In the next step, select
the stored secrets by name.

![Bindings showing b2-key-id, b2-application-key and restic-password as three masked secrets](../../../public/screenshots/backblaze-bindings.png)
![Bindings showing b2-key-id, b2-application-key and restic-password as three masked secrets](../../../public/screenshots/backblaze-bindings-dark.png)

## 3. Connect the bucket

Open **Backups → Add Repository**. Name it `Backblaze uploads`, set **Type** to
**S3-compatible** and choose **Backblaze B2** under **Storage provider**.

1. Paste the **Endpoint** from Backblaze. Citadel adds HTTPS and suggests a
   **Region**. For this example the region is `us-west-002`.
2. Enter the **Bucket** name separately. Choose an unused **Prefix** such as
   `citadel/uploads` to give this repository its own location inside the bucket.
3. Select the three secrets from the table. Leave **Session Token Secret** empty.
4. Select **Create repository**.

![Backblaze B2 repository with the endpoint, bucket, prefix, region and three stored secrets selected](../../../public/screenshots/backblaze-repository.png)
![Backblaze B2 repository with the endpoint, bucket, prefix, region and three stored secrets selected](../../../public/screenshots/backblaze-repository-dark.png)

## 4. Initialize and validate

Saving creates the Citadel settings. **Maintenance** opens automatically.
For the new, empty prefix in this example, select **Initialize** once to create
the encrypted Restic repository. Then select **Validate** and confirm the status
is **Ready**.

![Maintenance showing an uninitialized repository and the Initialize and Validate actions](../../../public/screenshots/backblaze-maintenance.png)
![Maintenance showing an uninitialized repository and the Initialize and Validate actions](../../../public/screenshots/backblaze-maintenance-dark.png)

**Already have snapshots?** Use the exact original bucket, prefix and Restic
password. Select **Validate** only. If Citadel reports that the repository
doesn't exist, check the location before proceeding. Never initialize a
location where you expect to find backups.

## 5. Back up the volume

1. Open **Backups → Add Backup Policy** and name the policy `Uploads to B2`.
2. Under **Source**, choose **Docker volume**, select the Platform and choose
   `app_uploads`. Keep **Consistency** set to **Live**.
3. Under **Destination**, choose **Backblaze uploads**. Leave **Retention** at
   `14` to keep the last 14 successful snapshots for this policy.
4. Leave the schedule and webhook disabled for this first run. Select **Save**.

![Docker volume app_uploads on Production Docker with Backblaze uploads as the repository and retention set to 14](../../../public/screenshots/backblaze-policy.png)
![Docker volume app_uploads on Production Docker with Backblaze uploads as the repository and retention set to 14](../../../public/screenshots/backblaze-policy-dark.png)

Select **Run** and follow **Prepare → Snapshot → Retention**. During **Snapshot**,
the **Current transfer** bar shows how much of the volume Restic has processed.
In this example, Restic has processed 15 MB of 24 MB. Small backups can finish
before Restic reports an intermediate percentage, so you may see only the stages.

![Backup in progress with Snapshot active, the current transfer at 62% and Retention still ahead](../../../public/screenshots/backblaze-progress.png)
![Backup in progress with Snapshot active, the current transfer at 62% and Retention still ahead](../../../public/screenshots/backblaze-progress-dark.png)

Even when the transfer reaches 100%, Citadel still needs to finish the snapshot
and check retention. Wait for **Succeeded** and confirm that **Snapshot** shows
**Available**. To reopen the summary, select **Runs → View logs** on the backup.

![Successful manual backup showing 48 files processed, an available snapshot and its ID](../../../public/screenshots/backblaze-snapshot.png)
![Successful manual backup showing 48 files processed, an available snapshot and its ID](../../../public/screenshots/backblaze-snapshot-dark.png)

## 6. Restore and check a file

1. In the policy's **Runs** tab, choose **Restore backup** on the successful run.
2. Select the original Platform. Change **Target Volume** to a new, unused name
   such as `app_uploads_check`. Leave **Overwrite existing target volume** off.
3. Select **Restore**. Wait for **Succeeded** under **Restore runs**.

![Restore Volume targeting app_uploads_check with overwrite switched off](../../../public/screenshots/backblaze-restore.png)
![Restore Volume targeting app_uploads_check with overwrite switched off](../../../public/screenshots/backblaze-restore-dark.png)

Open the Platform's **Docker Resources → Volumes**, select `app_uploads_check`
and choose **Browse**. Download the file you picked earlier. Compare its
contents or SHA-256 checksum with the original. The files should match, and
the application should still be using `app_uploads`.

## Next steps

- With Team's **Automated Operations**, [schedule a daily backup](/resources/backups#scheduled-backups)
  after the restore check. Confirm the **Run as** identity has access to the source and repository.
- Use Citadel retention and **Prune** to manage repository data. Avoid bucket
  rules that expire live files by age. New snapshots can depend on old data.
  Review [B2 object versions](https://www.backblaze.com/docs/cloud-storage-s3-compatible-api-bucket-versions)
  separately because older versions can remain billable.
- For Wasabi, Cloudflare R2, MinIO or Amazon S3, follow the
  [provider settings](/resources/backups#s3-compatible-repository-settings).
  The policy and restore steps are the same.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| **No Restic repository found** | **Validate** looks for a repository at the exact bucket and prefix. Use **Initialize** only after confirming the destination is new and empty. |
| **Access denied** | Check the key's bucket scope, read/write access and expiry. Verify that **Access Key Secret** holds the ID and **Secret Key Secret** holds the key value. |
| **Unavailable** | Check the endpoint, suggested region and HTTPS access from Core and the Docker host. Keep the bucket and prefix out of the endpoint. |
| **Invalid password** | Select the original Restic password for this location. Replacing the B2 key cannot recover a lost encryption password. |
| Restore target already exists | Choose another unused name. A cancelled or failed restore can leave a partially restored volume for inspection. |
