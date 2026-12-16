---
title: "Host updates with rootless Docker"
description: "Connect Core or an Agent to PackageKit through a filtered socket on a rootless Docker host."
---

Use this guide when **Platform → Security → Host & daemon → Rootless daemon** says **Reported**. If you see **Unknown**, [check the Docker setup](/operations/host-package-updates) first. [Managed Swarm workers](/resources/platforms/security#host-updates) use a per-node volume.

Citadel reports available OS updates. You install them with the host's package manager. These steps assume Ubuntu 24.04 or Debian 12 with systemd, filesystem ACLs and the standard Citadel containers. Run Docker commands on the host as the rootless daemon owner, using the original Docker context, Compose project and ordered files. Use `sudo` for host administration only.

If you are installing Core for the first time, complete the [rootless Docker installation](/getting-started/install#rootless-docker) first.

## 1. Check PackageKit and select the collector

```bash
docker info --format '{{json .SecurityOptions}}'
sudo apt-get update
sudo apt-get install packagekit packagekit-tools xdg-dbus-proxy acl
pkcon get-updates
```

Continue when Docker reports `name=rootless` and PackageKit lists packages or reports no updates. Choose **one** collector and keep the same Bash session for the next steps.

**Local Platform** — run this in the Core installation directory. If you use Compose overrides, include your usual `-f` arguments.

```bash
collector=core
container=$(docker compose ps -q server)
getent passwd 65532
getent passwd citadel-packagekit
```

The proxy must have a dedicated account named `citadel-packagekit` with UID `65532`. If both lookups return nothing, create it. If they identify different accounts or a different service, stop and resolve the conflict first.

```bash
sudo useradd --system --uid 65532 --no-create-home --shell /usr/sbin/nologin citadel-packagekit
```

If PackageKit requires authorization for unattended metadata refreshes, save this rule as `/etc/polkit-1/rules.d/49-citadel-packagekit.rules`, owned by root.

```js
polkit.addRule(function(action, subject) {
    if (subject.user === "citadel-packagekit" &&
        action.id === "org.freedesktop.packagekit.system-sources-refresh") {
        return polkit.Result.YES;
    }
});
```

**Direct or Edge Agent** — skip the Core account and polkit steps. On the Agent host, substitute the running Agent's container name. The standard Agent authenticates as container UID `0`. The filtered proxy runs as host root, so the daemon owner can request the allowed PackageKit operations. Proceed only if you intend to grant that access.

```bash
collector=agent
container=citadel-agent
```

## 2. Generate the proxy service

The [D-Bus proxy](https://manpages.debian.org/bookworm/xdg-dbus-proxy/xdg-dbus-proxy.1.en.html) authenticates with the collector's **container UID**. Socket permissions use its [mapped host UID](https://docs.docker.com/engine/security/rootless/uid-gid-mapping/). This script reads the running container's mapping and prints the service file. It leaves the host configuration unchanged.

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
  mapped=$(sudo cat "/proc/$pid/uid_map" | awk -v owner="$owner" -v uid="$inside" '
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
StateDirectoryMode=0700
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

Review the output and use `sudoedit /etc/systemd/system/citadel-packagekit-proxy.service` to save the unit beginning at `[Unit]`. Reserve `/var/lib/citadel-packagekit` for this proxy. The directory stays in place across restarts so Core can see a replacement socket. Keep the filter and never mount the host system bus into Citadel.

```bash
sudo systemctl daemon-reload
sudo systemctl enable citadel-packagekit-proxy.service
sudo systemctl restart citadel-packagekit-proxy.service
sudo getfacl -n /var/lib/citadel-packagekit /var/lib/citadel-packagekit/bus
```

The mapped UID needs search permission (`x`) on the directory and write permission (`w`) on the socket.

## 4. Connect the collector

**Local Platform** — schedule a brief Core restart. Check that no update or recovery is active. Review and save the original Compose files and private `.env` securely before editing. If in-app updates are registered, you will need to refresh registration after this change.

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

Use the original project and Compose files throughout. Verify that the local image tag still identifies the installed Core image before recreating it.

```bash
docker compose config --quiet
docker compose up -d --no-deps --no-build --pull never --wait server
docker compose exec -T --user 65532:0 server sh -c 'test -S /run/citadel-packagekit/bus && echo "Socket visible"'
```

For an **existing registered installation**, [refresh and verify registration](/operations/upgrade-and-rollback#refresh-an-existing-registration) before scheduling an in-app update. A successful package check alone does not verify update registration.

**Direct or Edge Agent** — add these options before the image name in the existing Agent command. Recreate just the Agent with its existing connection settings, identity and volumes.

```bash
--mount type=bind,src=/var/lib/citadel-packagekit,dst=/run/citadel-packagekit,readonly \
--env CITADEL_PACKAGEKIT_DBUS_ADDRESS=unix:path=/run/citadel-packagekit/bus
```

## 5. Verify the first check

Open **Platforms → your Platform → Security → Host updates**. Wait for **Up to date** or a count of available updates **and** a **Last successful check** time after setup. **Last known** can show an earlier success after a failed check. With Platform Write permission, use **Check again** while the host is online.

| Symptom | What to check |
| --- | --- |
| No unit printed | Check `docker inspect --format '{{.State.Pid}}' "$container"` for a running local container. The first UID range must map container root to the daemon owner. |
| Socket missing inside Core | Run `docker inspect --format '{{json .Mounts}}' "$(docker compose ps -q server)"`. Check the final override includes the directory bind and the proxy is running. |
| Permission denied | Compare the generated UID with `sudo getfacl -n /var/lib/citadel-packagekit{,/bus}`. Check the effective ACL mask. Regenerate and restart the unit after a mapping change. |
| Socket visible but check failed | Run `pkcon get-updates` on the host. Check the proxy account, metadata refresh rule and `sudo journalctl -b -u citadel-packagekit-proxy.service -u packagekit.service`. |
| No package check recorded | Verify the address in the running collector and its local Unix Docker socket. Recreate the collector if you changed its environment. |

See [Platform security](/resources/platforms/security) for workload protections and alerts.
