---
title: "Build a disaster recovery plan for Docker applications"
description: "Protect a private Docker registry with off-host backups, rehearse a restore on another server and prove a new host can pull the original image."
---

You publish your own Docker images to a private registry. When you add a
server, it pulls the same build that runs on your other machines. You want
that to work even if you have to replace the registry host.

A practical recovery plan starts with a test you can run while the original
server is still available. Can a clean Docker host pull a known image
from a restored registry and start a container from it?

The example uses [Distribution](https://distribution.github.io/distribution/about/deploying/),
a private Docker registry with one persistent volume. Citadel backs up
that volume to S3 and restores it on a second Docker host. The same
approach works for other applications once you know what data to protect
and how to verify it.

```mermaid
flowchart LR
    accTitle: What survives the registry server failure
    accDescr: Citadel backs up the application's named volume to S3. On the replacement host, the application needs both the restored volume and separately saved configuration and credentials.
    App[Original application] --> Data[(Named volume)]
    Data -->|Citadel backup| S3[(S3)]
    S3 -->|Restore| Copy[(New volume)]
    Copy --> Replacement[Recovered application]
    Kit[Config and credentials] --> Replacement
```

**Community** includes on-demand backup and cross-host restore from S3.
**Team** adds [scheduled backups](/resources/backups#scheduled-backups).

## Defining a useful recovery target

A backup schedule answers how often you intend to take a snapshot. Two
other questions determine whether that schedule works for your application.

| Decision | Example for a private registry |
| --- | --- |
| How much work could you repeat? | If every image can be republished from retained build artifacts, a daily snapshot might be enough. An image that exists only in the registry needs protection before you discard the original build. |
| How long can deployments wait? | Measure from the start of recovery to the first successful request to a container running an image pulled from the replacement. Include host preparation, the restore and the time it takes clients to reach it. |

For this registry, a recovery record pairs the snapshot ID and time with
the repository name and digest of an image published before the snapshot.
A digest identifies the exact build even if the tag moves later.

## What to keep off-host

In this installation, Distribution stores manifests and layers in one
Docker volume, `registry_data`. The snapshot contains that volume.
Keep the following items off-host as well.

| What the replacement needs | Recovery source |
| --- | --- |
| `compose.yml` and `registry.yml` | A protected copy of the Stack files outside the failed host |
| TLS certificate, private key and login file | Protected storage, with a way to reissue the certificate |
| S3 endpoint, bucket, prefix, access keys and Restic password | Saved repository settings and a separate password manager |
| Image references, digests and associated snapshot IDs | A release record outside the registry host |

Citadel Core and its database run separately. The plan assumes both
remain available. If you also lose Core, start with [control plane recovery](/operations/control-plane-recovery).

### Hosts for the rehearsal

The example uses a Citadel administrator account and three Docker
Standalone Platforms on a private network. [Direct Agents](/operations/agent)
or [Edge Agents](/operations/edge-agent) connect them to a separate Core.

| Platform | Role | Requirements |
| --- | --- | --- |
| Production Docker | Original registry | Private DNS name, port 5000, S3 access and `registry_data` |
| Recovery Docker | Replacement registry | Port 5000, S3 access and room to stage and restore the snapshot |
| Test Docker | Clean client | Same OS and CPU architecture as the source, empty image cache and port 8080 restricted to the test network |

Both registry hosts need [permission for the host mounts](/resources/platforms/security#workload-protections),
Docker API 1.45 or newer and Compose with volume subpath support for
[Stack files](/resources/stacks/web-editor#attach-project-files).
Pull `registry:3.1.1` from Docker Hub on both hosts before the rehearsal.
This provides a local image for file staging and keeps the replacement
independent of the unavailable registry.

The registry runs as a Web Editor Stack named `private-registry`.
Its [Stack files](#the-registry-stack) mount `registry_data` at
`/var/lib/registry` and load TLS and authentication files from the host.
Prepare those files and deploy the Stack on **Production Docker** first.
The [published port](https://docs.docker.com/engine/network/port-publishing/)
mapping listens on all host interfaces by default. Restrict port 5000
at the network boundary before starting the registry.

The example uses a disposable registry and a private DNS name,
`registry.example.com`. The rehearsal keeps the recovered copy isolated
from normal writers. Restrict access to the restored copy to the test client
and its administrator. Replace the example hostname and IPs throughout
with the addresses from your network.

## Recording an image digest

In daily use, the build log supplies the digest from the final image push.
For the rehearsal, a small Nginx image gives you a predictable response
to check. The following commands run on **Production Docker**, leaving
**Test Docker** with an empty image cache.

```bash
REGISTRY=registry.example.com:5000
curl -sS -o /dev/null -w '%{http_code}\n' "https://$REGISTRY/v2/"
```

An anonymous request to this registry returns **401**. A certificate error
or anonymous **200** warrants checking TLS and authentication before
publishing anything.

```bash
docker login "$REGISTRY" --username drill
docker pull nginx:alpine
docker tag nginx:alpine "$REGISTRY/ops/probe:v1"
docker push "$REGISTRY/ops/probe:v1"
docker logout "$REGISTRY"
```

Read the [registry digest](https://docs.docker.com/reference/cli/docker/image/pull/)
from the successful push output.
The local image ID and the Docker Hub digest can differ. You save
the push digest off-host and keep **Test Docker** free of cached images.
Record the full `sha256:…` value, including the prefix.

In **Providers → Container Registries**, `private-images` is an active
**Custom** Registry with host `registry.example.com:5000` and an empty
**Namespace**. In the example the `registry-drill` credential contains
the test login. Citadel checks the [Custom credentials](/resources/registries)
when it uses them for a pull.

![Custom registry with its host and port, an empty namespace and the registry-drill credential selected](../../../public/screenshots/registry-connection.png)
![Custom registry with its host and port, an empty namespace and the registry-drill credential selected](../../../public/screenshots/registry-connection-dark.png)

## Protecting the registry volume

The S3 endpoint is reachable from both registry hosts. The backup runs on
the original Platform and the [restore runs on the target Platform](/resources/backups#restores).
A repository on the original host's filesystem would tie recovery to that host.

Under **Configuration → Bindings**, Citadel stores the S3 access key,
secret key and Restic repository password as [encrypted secrets](/guides/backblaze-b2#2-store-three-secrets-in-citadel).
The **Registry backups** repository uses a private S3-compatible bucket
outside both hosts and a dedicated prefix, `citadel/registry-drill`.
Only the new, empty location needs initialization. Validation confirms
the repository is **Ready**.

The **Registry data** policy selects **Docker volume → Production Docker
→ registry_data**, **Registry backups** and **Live** consistency. Set
retention to 14 successful runs and save the policy. Before starting the
rehearsal, make sure automatic redeployments or drift repairs cannot
restart the registry during the backup.

![Registry data policy selecting registry_data on Production Docker and the Registry backups repository](../../../public/screenshots/registry-policy.png)
![Registry data policy selecting registry_data on Production Docker and the Registry backups repository](../../../public/screenshots/registry-policy-dark.png)

### The maintenance window

**Live** leaves containers running. During the maintenance window, you
pause pushes, wait for uploads and garbage collection to finish, then
select **Stop** on the Stack. Once the registry container has stopped,
you run the policy and check **Runs** for a successful backup with an
**Available** snapshot.

Record the snapshot ID and time alongside the digest. Start the Stack
and check the known image before allowing writes again. If the run
failed, keep the previous recovery record and arrange another window.
When using **Team → Automated Operations**, a schedule starts the backup
only. You still need to coordinate the pause in writes for the entire run.

The snapshot timestamp now has a practical meaning. Comparing it with
the build log tells you which images might need republishing. A
**Backup Run Failed** [notification](/resources/alert-rules#notification-channels)
gives you a chance to take another snapshot before that list grows.

## Restoring to another host

Once the original registry is back in service, you can rehearse the rest
of the plan without interrupting its clients. The recovery host has its
own disk and a separate Stack. It uses the snapshot and the
separately saved configuration, TLS files and credentials.

```mermaid
flowchart LR
    accTitle: Restore and verify the replacement registry
    accDescr: Citadel restores the S3 snapshot to a new volume on Recovery Docker. Distribution uses that volume and the separately recovered configuration. Test Docker pulls the recorded digest through the original hostname.
    S3[(S3)] -->|Restore| Copy[(New volume)]
    Copy --> Replacement[Recovery Docker]
    Kit[Config, TLS and logins] --> Replacement
    Replacement -->|Pull by digest| Client[Test Docker]
```

From the recorded run, you select **Restore backup**, check
the snapshot ID and set **Target Platform** to **Recovery Docker**.
The destination is a new volume, `registry_data_recovered`, with
**Overwrite existing target volume** off.

![Restore Volume dialog targeting Recovery Docker and registry_data_recovered with overwrite disabled](../../../public/screenshots/registry-restore.png)
![Restore Volume dialog targeting Recovery Docker and registry_data_recovered with overwrite disabled](../../../public/screenshots/registry-restore-dark.png)

Once **Restore runs** shows **Succeeded**, the expected `docker/registry/v2/`
directory appears under **Docker Resources → Volumes → Browse**. A failed
restore can leave a partial copy on disk. In that case, check the logs,
S3 access and available disk space before retrying with a fresh volume name.

You restore the TLS and login files at their original host
paths and create a Web Editor Stack called `recovered-registry` on
**Recovery Docker**. It uses the [original Stack files](#the-registry-stack)
with one change to the top-level `volumes` block in `compose.yml`.

```yaml
volumes:
  data:
    name: registry_data_recovered
    external: true
```

The service still mounts `data:/var/lib/registry`. With `external: true`,
Compose stops if the named volume is missing. A typo here could otherwise
start a registry that accepts logins while serving an empty catalog.

### Verifying the manifest

With the replacement Stack running, a direct request from **Test Docker**
to the replacement's private IP
checks the recovered manifest. The `--resolve` option keeps the original
TLS hostname and applies only to this request. The example uses a
placeholder IP and digest. Replace both before running it. Curl prompts
for the `drill` account password.

```bash
REGISTRY=registry.example.com:5000
NEW_IP=192.0.2.20
DIGEST='sha256:<64 hex digits from the push>'
curl -fsSI --noproxy '*' --resolve "$REGISTRY:$NEW_IP" --user drill \
  -H 'Accept: application/vnd.oci.image.manifest.v1+json, application/vnd.oci.image.index.v1+json' \
  -H 'Accept: application/vnd.docker.distribution.manifest.v2+json, application/vnd.docker.distribution.manifest.list.v2+json' \
  "https://$REGISTRY/v2/ops/probe/manifests/$DIGEST"
```

The response is **HTTP 200** and `Docker-Content-Digest` matches the
recorded digest. This confirms that the replacement serves the expected
manifest. A client still needs to download the layers.

### A pull from a clean host

For the rehearsal, only **Test Docker** resolves `registry.example.com`
to the recovery host. A private DNS override scoped to this test host
keeps production traffic on the original server. The Docker daemon must
resolve the replacement address and trust its certificate. Leave Citadel's
`private-images` Registry on the original hostname and port.

Repeat the anonymous check on **Test Docker** without a forced address.
Use the shell where you set `REGISTRY`, `NEW_IP` and `DIGEST`.

```bash
curl -sS --noproxy '*' -o /dev/null -w '%{remote_ip} %{http_code}\n' "https://$REGISTRY/v2/"
```

Expect the recovery host's address (`$NEW_IP`) and `401`. This checks
the client resolver. The registry logs below verify where Docker actually
connected.

**Test Docker** has no cached copy of the probe. A new container created
through **Deployments → Add Deployment** exercises the saved Registry
credential and downloads the image layers.

| Deployment setting | Value |
| --- | --- |
| Platform and name | **Test Docker**, `registry-probe` |
| Image Source and Registry | **External**, `private-images` |
| Image Reference | `registry.example.com:5000/ops/probe@sha256:<digest>` with the 64 hex digits from the push |
| Network and Ports | `bridge`, `8080:80/tcp` |

Save and **Deploy**. After **Activities** shows success, use the same shell
on **Test Docker** with `REGISTRY` and `DIGEST` still set. Inspecting the
exact reference checks that Docker has the recorded image locally.

```bash
docker image inspect "$REGISTRY/ops/probe@$DIGEST" --format '{{json .RepoDigests}}'
curl -fsS http://127.0.0.1:8080/
```

Look for the recorded digest and **Welcome to nginx!** Both registries
can serve that image. Check **Services → Logs** on `recovered-registry`
on **Recovery Docker** for requests from the test client at the
deployment time. Look for downloads under `/v2/ops/probe/blobs/`.
The earlier curl check only requested the manifest. If you cannot
confirm a pull from the recovery host, check the daemon's DNS, proxy
and cache before accepting the result.

Record the elapsed time, snapshot ID and verified digest together. One
probe covers one image. Critical releases deserve their own
checks against the build log.

After the rehearsal, remove the test Deployment and DNS override, confirm
the normal address resolves again and retire the isolated copy. The restored data
and any copied credentials need the same protection as the originals.

## A permanent cutover

If the original server fails, pause builds and pushes and isolate the old
host so a later restart cannot create two writable registries. Keep its
Platform, Stack and backup history in Citadel. The latest successful run
with an **Available** snapshot is the starting point.

The same manifest and clean-host checks establish whether the replacement
is ready. This time the private DNS change applies to all clients. Verify
the new address and a pull through normal DNS before resuming deployments.

The original **Registry data** policy still points to **Production Docker**.
Before allowing new pushes, you create a policy for **Recovery Docker**
and `registry_data_recovered`. With writers paused, you stop
the recovered registry for the snapshot, verify the first successful
backup and restart the Stack.

Any images published after the snapshot need checking against the build
records. Republish missing images from trusted artifacts and verify their
digests before relying on them.

## Other storage layouts

For a file-sharing service, the equivalent of pulling an image is signing
in, downloading a known file and comparing its checksum with the original.
The useful recovery check depends on data that existed before the failure.

| Storage layout | Recovery decision |
| --- | --- |
| One named volume | Restore under a new name and keep the original container mount path. |
| Several related volumes | Pause writes across all services for the entire backup. Citadel snapshots volumes separately. Recover the matching set before starting the application. |
| Host files or directories | Protect them separately. Restore [bind-mount snapshots](/resources/backups#bind-mount-backups-and-restores) to prepared paths and verify permissions. |
| A database | Pair the files with a compatible database backup and test both together. See [backup consistency](/resources/backups#backup-consistency). |

## The registry Stack

The primary Stack, `private-registry`, uses **Web Editor** and **Docker Hub**.
Its `compose.yml` assigns the volume a fixed name and mounts the credentials
read-only from the host.

```yaml
services:
  registry:
    image: registry:3.1.1
    restart: unless-stopped
    security_opt:
      - no-new-privileges:true
    ports:
      - "5000:5000"
    configs:
      - source: registry_config
        target: /etc/distribution/config.yml
    volumes:
      - data:/var/lib/registry
      - /srv/registry/tls:/tls:ro
      - /srv/registry/auth:/auth:ro
configs:
  registry_config:
    file: ./registry.yml
volumes:
  data:
    name: registry_data
```

The second file, `registry.yml`, is a **Configuration file** under **Files**.
It tells [Distribution](https://distribution.github.io/distribution/about/configuration/)
where to store images and how to authenticate clients.

```yaml
version: 0.1
storage:
  filesystem:
    rootdirectory: /var/lib/registry
http:
  addr: ":5000"
  tls:
    certificate: /tls/fullchain.pem
    key: /tls/privkey.pem
auth:
  htpasswd:
    realm: Registry
    path: /auth/htpasswd
```

The certificate covers the private DNS name. For a private CA, each
[Docker daemon trusts the CA](https://docs.docker.com/engine/security/certificates/),
as do the machines running curl. Port 5000 is accessible only to authorized
clients.

On each registry host, the certificate chain lives at `/srv/registry/tls/fullchain.pem`
and the private key at `/srv/registry/tls/privkey.pem`. The recovery host
needs a certificate valid for the same hostname.

The example uses a bcrypt login file. On a fresh host, an administrator
runs the following as root with `htpasswd` from `apache2-utils` on Debian
or Ubuntu. Use a new directory for the drill. If the auth directory already
exists, the command stops before `htpasswd -c` can replace a password file. The replacement host uses
the saved file instead.

```bash
(
  set -e
  umask 077
  mkdir -p /srv/registry
  mkdir /srv/registry/auth
  htpasswd -cB /srv/registry/auth/htpasswd drill
)
```

The disposable `drill` account can also push images. For production, use
separate identities and an authorization service that limits
deployment credentials to pulls.
