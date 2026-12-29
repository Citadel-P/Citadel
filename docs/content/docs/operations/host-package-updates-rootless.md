---
title: "Host updates with rootless Docker"
description: "Connect Core or an Agent to PackageKit through a filtered socket on a rootless Docker host."
---

Follow this guide when **Security → Host & daemon → Rootless daemon** says **Reported**. If you are unsure, [check the Docker setup](/operations/host-package-updates#choose-the-docker-setup). For [managed Swarm workers](/resources/platforms/security#host-updates), use the per-node socket volume instead.

Citadel reports available OS updates. You install them separately with the host's package manager. These steps assume Ubuntu 24.04, Ubuntu 26.04 or Debian 12 with systemd, filesystem ACLs and the standard Citadel containers.

## 1. Check PackageKit and select the collector

Run Docker commands in **Bash as the rootless daemon owner** on the host being monitored. Use the same local Docker socket and context as the running collector. Use an administrator account for `sudo` commands if the daemon owner has no sudo access.

```bash
docker info --format '{{json .SecurityOptions}}'
```

Continue only if the output includes `name=rootless`. If needed, [select the original rootless socket](/getting-started/install#rootless-docker) first.

```bash
sudo apt-get update &&
sudo apt-get install packagekit xdg-dbus-proxy acl
```

On **Ubuntu 26.04**, PackageKit includes `pkgcli`. The separate `packagekit-tools` package is unavailable.

```bash
pkgcli list-updates
```

On **Ubuntu 24.04 or Debian 12**, install the client separately.

```bash
sudo apt-get install packagekit-tools &&
pkcon get-updates
```

Continue when PackageKit lists packages or reports no updates. If it fails, check `sudo journalctl -b -u packagekit.service` first. Keep the daemon owner's Bash session open for step 2. Choose **one** path for this host.

- **Local Platform** — [configure the Core proxy account](#local-platform).
- **Direct or Edge** — [select the Agent](#direct-or-edge-agent) and skip the Core account setup.

### Local Platform

Start in the original Core installation directory. Identify the running Core, especially if this daemon hosts multiple installations.

```bash
docker ps --filter label=com.docker.compose.service=server --format '{{.Names}}'
```

Replace `CORE_CONTAINER` with that name. The output shows the directory, project and ordered Compose files.

```bash
docker inspect --type container --format '{{index .Config.Labels "com.docker.compose.project.working_dir"}} {{index .Config.Labels "com.docker.compose.project"}} {{index .Config.Labels "com.docker.compose.project.config_files"}}' CORE_CONTAINER
```

Use the same `-p` and `-f` arguments for **every** Compose command below if you used them during installation.

```bash
collector=core
container=$(docker compose ps -q server)
docker inspect --type container --format '{{.Name}} {{.State.Status}}' "${container:?No running Core in this project}"
```

Stop if the name differs or the status is not `running`. The published Core uses UID `65532` inside the container. Its proxy needs a dedicated account with that UID.

Check both the account name and the numeric UID on the Docker host.

```bash
getent passwd 65532
getent passwd citadel-packagekit
```

If both lookups identify the same dedicated account with UID `65532`, reuse it. Stop if the results disagree or the account belongs to another service. Create the account only if both lookups return nothing.

```bash
sudo useradd --system --uid 65532 --no-create-home --shell /usr/sbin/nologin citadel-packagekit
```

Use `sudoedit /etc/polkit-1/rules.d/49-citadel-packagekit.rules` to save this root-owned rule. It lets the proxy account refresh repository metadata without an interactive prompt.

```js
polkit.addRule(function(action, subject) {
    if (subject.user === "citadel-packagekit" &&
        action.id === "org.freedesktop.packagekit.system-sources-refresh") {
        return polkit.Result.YES;
    }
});
```

Continue to [generate the proxy service](#2-generate-the-proxy-service).

### Direct or Edge Agent

Skip the Core account and polkit steps. List the running containers on the Agent host.

```bash
docker ps --format '{{.Names}}  {{.Image}}'
```

Replace `citadel-agent` with the running Agent’s name.

```bash
collector=agent
container=citadel-agent
docker inspect --type container --format '{{.Name}} {{.State.Status}}' "$container"
```

The standard Agent uses container UID `0`. The proxy runs as host root, so the daemon owner can request the allowed PackageKit operations. Proceed only if you intend to grant that access.

## 2. Generate the proxy service

The [D-Bus proxy](https://manpages.debian.org/bookworm/xdg-dbus-proxy/xdg-dbus-proxy.1.en.html) authenticates with the collector's **container UID**. Socket permissions use its [mapped host UID](https://docs.docker.com/engine/security/rootless/uid-gid-mapping/). This script reads the running container's mapping and prints the service file. Run it in the same Bash session as step 1. It leaves the host configuration unchanged.

```bash
(
  set -euo pipefail
  owner=$(id -u)
  pid=$(docker inspect --type container --format '{{.State.Pid}}' "${container:?Select a collector first}")
  [[ $owner != 0 && $pid =~ ^[1-9][0-9]*$ ]] || exit 1
  case "${collector:?Select a collector first}" in
    core)
      inside=65532
      account=citadel-packagekit
      [[ $(id -u "$account") == "$inside" ]] || exit 1
      ;;
    agent) inside=0; account=root ;;
    *) exit 1 ;;
  esac
  map=/proc/$pid/uid_map
  reader=(cat)
  if [[ ! -r $map ]]; then reader=(sudo cat); fi
  mapped=$("${reader[@]}" "$map" | awk -v owner="$owner" -v uid="$inside" '
    $1 == 0 && $2 == owner && $3 == 1 { rootless = 1 }
    $1 <= uid && uid < $1 + $3 { host = $2 + uid - $1 }
    END { if (!rootless || host <= 0) exit 1; printf "%.0f", host }')
  access="u:$owner:r-x"
  if [[ $mapped != "$owner" ]]; then access="$access,u:$mapped:--x"; fi
  echo "Socket access for host UID $mapped" >&2
  cat <<UNIT
[Unit]
Description=Filtered PackageKit socket for Citadel
Requires=dbus.socket
After=dbus.socket

[Service]
User=$account
StateDirectory=citadel-packagekit
StateDirectoryMode=0750
UMask=0007
ExecStartPre=/usr/bin/setfacl --set=u::rwx,$access,g::---,o::---,d:u::rwx,d:u:$mapped:rw-,d:g::---,d:o::--- /var/lib/citadel-packagekit
UNIT
  cat <<'UNIT'
ExecStart=/usr/bin/xdg-dbus-proxy unix:path=/run/dbus/system_bus_socket /var/lib/citadel-packagekit/bus \
  --filter \
  --call=org.freedesktop.PackageKit=org.freedesktop.PackageKit.CreateTransaction \
  --call=org.freedesktop.PackageKit=org.freedesktop.PackageKit.Transaction.SetHints \
  --call=org.freedesktop.PackageKit=org.freedesktop.PackageKit.Transaction.RefreshCache \
  --call=org.freedesktop.PackageKit=org.freedesktop.PackageKit.Transaction.GetUpdates \
  --broadcast=org.freedesktop.PackageKit=org.freedesktop.PackageKit.UpdatesChanged \
  --broadcast=org.freedesktop.PackageKit=org.freedesktop.PackageKit.Transaction.*
Restart=on-failure

[Install]
WantedBy=multi-user.target
UNIT
)
```

If no unit appears, check the selected container, account and UID mapping. Do not guess the mapped UID. Run the generator again if the daemon owner or subordinate ID range changes.

## 3. Create the filtered socket

Copy only the service definition, from `[Unit]` through `WantedBy=multi-user.target`. Keep the printed host UID for the permission check. Use `sudoedit /etc/systemd/system/citadel-packagekit-proxy.service` to save the unit. Reserve `/var/lib/citadel-packagekit` for this proxy. The directory stays in place across restarts so the collector can see a replacement socket. Keep the filter and never mount the host system bus into Citadel.

```bash
sudo systemctl daemon-reload &&
sudo systemctl enable citadel-packagekit-proxy.service &&
sudo systemctl restart citadel-packagekit-proxy.service &&
sudo timeout 10 sh -c 'until test -S /var/lib/citadel-packagekit/bus; do sleep 0.2; done' &&
sudo getfacl -n /var/lib/citadel-packagekit /var/lib/citadel-packagekit/bus
```

If the command times out, check `sudo journalctl -b -u citadel-packagekit-proxy.service` before proceeding.

Check the **effective** permissions. The daemon owner needs `r-x` on the directory. The mapped collector UID needs `x` on the directory and `w` on the socket. The owning group and other users should have `---`.

If the directory lists `#effective:---` for a named user, check `StateDirectoryMode`. On Ubuntu 26.04, systemd reapplies the directory mode after `ExecStartPre`. Using `0700` clears the ACL mask even when the proxy is active. The generated `0750` keeps the mask at `r-x` while `group::---` denies the owning group access. After correcting an existing unit, repeat the commands above.

## 4. Connect the collector

Choose [Core](#connect-core) for a Local Platform or [the Agent](#connect-a-direct-or-edge-agent) for a remote Platform.

### Connect Core

Plan a brief Core restart. Check that no update or recovery is active. Save private copies of `.env` and all Compose files. If you use in-app updates, [verify the previous registration](/getting-started/install#automatic-update-setup) before changing files. Resolve any earlier mismatch separately. A refresh accepts the entire configuration.

Append this entry to the existing `services.server.volumes` list, preserving the rootless Docker socket, daemon data and all other mounts. Keep these exact paths and read-only access. If an overlay replaces the list with `!override`, edit the final list. For CI-managed installations, make the change through the deployment configuration so it survives recreation.

```yaml
- type: bind
  source: /var/lib/citadel-packagekit
  target: /run/citadel-packagekit
  read_only: true
  bind:
    create_host_path: false
```

Set this once in the server's `.env` file.

```dotenv
CITADEL_PACKAGEKIT_DBUS_ADDRESS=unix:path=/run/citadel-packagekit/bus
```

Check the image before recreating Core. Run every Compose command from the installation directory with the original project and ordered files.

```bash
docker compose config --quiet &&
docker compose config --images &&
container=$(docker compose ps -q server) &&
image=$(docker inspect --type container --format '{{.Config.Image}}' "${container:?No running Core}") &&
docker inspect --type container --format 'Running  {{.Config.Image}} {{.Image}}' "$container" &&
docker image inspect --format 'Local    {{.Id}}' "$image"
```

Continue only if the running Core reference appears in the Compose image list and the **Running** and **Local** image IDs match. A tag such as `latest` can point to a different local image even with `--pull never`.

```bash
docker compose up -d --no-deps --no-build --pull never --wait server &&
docker compose exec -T --user 65532:0 server sh -c 'test -S /run/citadel-packagekit/bus && echo "Socket visible"'
```

Expect **Socket visible**. If in-app updates are registered, [refresh and verify registration](/operations/upgrade-and-rollback#refresh-an-existing-registration) now. A successful package check alone does not verify registration.

### Connect a Direct or Edge Agent

Recreate only the Agent on its Docker host. Keep its image, connection settings, mounts and identity. For an [enrolled Edge Agent](/operations/edge-agent#reconnects), preserve the original `/app/data` volume and key paths. Remove the spent enrollment token. Supplying a new token can reset the saved identity.

For `docker run`, insert these options before the image name in the existing command.

```text
--mount type=bind,src=/var/lib/citadel-packagekit,dst=/run/citadel-packagekit,readonly \
--env CITADEL_PACKAGEKIT_DBUS_ADDRESS=unix:path=/run/citadel-packagekit/bus
```

For Compose, append the [same directory bind shown for Core](#connect-core) to the **Agent** service's `volumes` and add the address to that service's `environment`. Preserve the other entries. Recreate only that service.

Check for **Socket visible** in the new Agent. Use the new container name if it changed.

```bash
docker exec "$container" sh -c 'test -S /run/citadel-packagekit/bus && echo "Socket visible"'
```

## 5. Verify the first check

Open **Platforms → your Platform → Security → Host updates**. The collector checks automatically at startup and refreshes metadata every six hours. Opening the page shows the saved result. Administrators and users with Platform Write and **Manage Platform security** can select **Check again** to request a refresh while the Platform is online. Requests during the one-minute cooldown are combined.

Look for **Up to date** or an available update count **and** a **Last successful check** time after setup. **Last known** can show an earlier result after a failure. Seeing the socket inside the container only confirms that the mount is visible.

| Symptom | What to check |
| --- | --- |
| No unit printed | Check `docker inspect --format '{{.State.Pid}}' "$container"` for a running local container. The first UID range must map container root to the daemon owner. |
| Socket missing inside Core | Run `docker inspect --format '{{json .Mounts}}' "$(docker compose ps -q server)"`. Check the final override includes the directory bind and the proxy is running. |
| Permission denied | Compare the generated UID with `sudo getfacl -n /var/lib/citadel-packagekit{,/bus}`. Check the effective ACL mask. Regenerate and restart the unit after a mapping change. |
| Socket visible but check failed | Run `pkgcli list-updates` or `pkcon get-updates` on the host, as in step 1. Check the proxy account, metadata refresh rule and `sudo journalctl -b -u citadel-packagekit-proxy.service -u packagekit.service`. |
| No package check recorded | Verify the address in the running collector and its local Unix Docker socket. Recreate the collector if you changed its environment. |

See [Platform security](/resources/platforms/security) for workload protections and alerts.
