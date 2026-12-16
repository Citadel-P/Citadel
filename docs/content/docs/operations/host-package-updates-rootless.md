---
title: "Host updates with rootless Docker"
description: "Connect Citadel Core or an Agent on rootless Docker to a filtered PackageKit socket on the Linux host."
---

Use this guide when **Platform → Security → Host & daemon → Rootless daemon** says **Reported**. For [rootful Docker or an unknown setup](/operations/host-package-updates), check the daemon first. For [managed Swarm workers](/resources/platforms/security#host-updates), configure each node separately.

Citadel reads available OS updates through PackageKit. You install updates with the host's package manager. This example assumes Ubuntu 24.04 or Debian 12 with systemd, the standard Citadel images and an existing rootless Docker installation.

## 1. Identify the collector

Work on the Docker host that runs **Core** for a Local Platform or the **Agent** for a Direct or Edge Platform. Run Docker commands as the rootless daemon owner, using the same Docker context, Compose project and files as the running installation. Use `sudo` only for host administration.

```bash
docker info --format '{{json .SecurityOptions}}'
id -u
```

For Core, run `container=$(docker compose ps -q server)`. For an Agent, set `container` to its running container name. Read the mapping from the host.

```bash
pid=$(docker inspect --format '{{.State.Pid}}' "$container")
sudo cat "/proc/$pid/uid_map"
```

Confirm that Docker reports `name=rootless`. Record the daemon owner's UID from `id -u`. The [UID mapping](https://docs.docker.com/engine/security/rootless/uid-gid-mapping/) shows the first container UID, first host UID and number of IDs in each range. For example, a daemon owned by UID `1000` might show this mapping.

```text
         0       1000          1
         1     100000      65536
```

The [D-Bus proxy](https://manpages.debian.org/bookworm/xdg-dbus-proxy/xdg-dbus-proxy.1.en.html) forwards the collector's authentication request and presents the proxy's own credentials to the host bus. Run the proxy under the numeric UID the collector sends **inside** the container. Grant socket access to the **mapped host UID** through a filesystem access control list (ACL).

| Collector | Container UID and proxy UID | Host UID for socket access in this example |
| --- | --- | --- |
| Core | `65532` | `100000 + (65532 - 1) = 165531` |
| Direct or Edge Agent | `0` | `1000`, the daemon owner |

Use the row containing your collector's UID. Add its offset from the first container UID to the first host UID. Stop if the mapping is missing or the collector runs under a custom user. Never create a login account for a subordinate UID.

## 2. Prepare PackageKit on the host

```bash
sudo apt-get update
sudo apt-get install packagekit packagekit-tools xdg-dbus-proxy acl
pkcon get-updates
```

Continue when PackageKit returns a package list or reports no updates. For **Core**, follow the [dedicated account and polkit instructions](/operations/host-package-updates#2-expose-a-filtered-d-bus-socket) for UID `65532`, then return here before creating the service. Only grant permission to refresh repository metadata. For an **Agent**, skip the account and polkit steps.

## 3. Create the filtered socket

Save the following unit as `/etc/systemd/system/citadel-packagekit-proxy.service`, owned by root. Use a dedicated directory on a filesystem that supports ACLs. The directory stays in place across proxy restarts so the container can see a replacement socket.

**Core** — replace `1000` with the daemon owner's UID and both occurrences of `165531` with Core's mapped UID. The daemon owner can access the mount source. Only the proxy and the mapped collector can connect to the socket.

```ini
[Unit]
Description=Filtered PackageKit socket for Citadel
Requires=dbus.socket
After=dbus.socket

[Service]
User=citadel-packagekit
StateDirectory=citadel-packagekit
StateDirectoryMode=0700
UMask=0007
ExecStartPre=/usr/bin/setfacl --set=u::rwx,u:1000:r-x,u:165531:--x,g::---,o::---,d:u::rwx,d:u:165531:rw-,d:g::---,d:o::--- /var/lib/citadel-packagekit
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
```

**Direct or Edge Agent** — the standard Agent runs as container UID `0`. This requires a host administrator to run the filtered proxy as root. The rootless daemon owner will be able to request the allowed PackageKit operations. If that access is acceptable, replace only the `User` and `ExecStartPre` lines above with these lines, substituting the daemon owner's UID for both occurrences of `1000`.

```ini
User=root
ExecStartPre=/usr/bin/setfacl --set=u::rwx,u:1000:r-x,g::---,o::---,d:u::rwx,d:u:1000:rw-,d:g::---,d:o::--- /var/lib/citadel-packagekit
```

Start the proxy and inspect the effective permissions.

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now citadel-packagekit-proxy.service
sudo getfacl -n /var/lib/citadel-packagekit /var/lib/citadel-packagekit/bus
```

The mapped UID needs search permission (`x`) on the directory and write permission (`w`) on the socket. Check the effective ACL mask if either is missing. After editing a running unit, reload systemd and restart the service. Keep the method filter in place and never mount the host system bus into Citadel.

## 4. Connect the collector

**Local Platform** — append this bind mount to the existing `server.volumes` list in your rootless Compose configuration. Keep all existing mounts, including the rootless Docker socket and Citadel data. If your deployment generates an override with `!override`, add the mount to the source of that final list so it survives redeployment.

```yaml
- type: bind
  source: /var/lib/citadel-packagekit
  target: /run/citadel-packagekit
  read_only: true
  bind:
    create_host_path: false
```

Add the following setting to the installation's `.env` file read by the server.

```dotenv
CITADEL_PACKAGEKIT_DBUS_ADDRESS=unix:path=/run/citadel-packagekit/bus
```

From the installation directory, use your usual Compose files and project name for both commands.

```bash
docker compose up -d --no-deps server
docker compose exec -T --user 65532:0 server sh -c 'test -S /run/citadel-packagekit/bus && echo "Socket visible"'
```

**Direct or Edge Agent** — add these options before the image name in the existing Agent command. Recreate the Agent with its existing connection settings, identity and volumes.

```bash
--mount type=bind,src=/var/lib/citadel-packagekit,dst=/run/citadel-packagekit,readonly \
--env CITADEL_PACKAGEKIT_DBUS_ADDRESS=unix:path=/run/citadel-packagekit/bus
```

## 5. Verify the first check

Open **Platforms → your Platform → Security → Host updates**. Confirm that **Last successful check** shows a current time. A visible socket alone cannot confirm D-Bus authentication or permission to refresh metadata.

If the check fails, compare the UID map with the ACLs and check `sudo journalctl -b -u citadel-packagekit-proxy.service -u packagekit.service`. Recheck the mapping if you move the installation to another Docker account. See [check results and troubleshooting](/operations/host-package-updates#4-verify-the-result-in-citadel) and the [Platform security guide](/resources/platforms/security).
