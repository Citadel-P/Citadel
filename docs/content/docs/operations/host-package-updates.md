---
title: "Set up host update monitoring"
description: "Connect PackageKit on a Linux Docker host to Citadel and verify the result in Platform Security."
---

Use **Platform → Security → Host updates** to see which OS packages have updates available. Citadel refreshes package metadata and reports candidates. You choose when to install them through the host's package manager. See [Platform security](/resources/platforms/security) for workload protections and alerts.

## Choose the Docker setup

Check **Security → Host & daemon → Rootless daemon** on the Platform you want to monitor. If it says **Unknown**, run `docker info --format '{{json .SecurityOptions}}'` against that same daemon. For Direct and Edge connections, check the Agent's host.

- **Reported** or `name=rootless` in Docker's output — follow [Host updates with rootless Docker](/operations/host-package-updates-rootless).
- **Rootful Docker** without user namespace remapping — continue below. If Docker reports `name=userns` alone, verify the collector's host UID and socket permissions before configuring the proxy. The UID examples below assume no remapping.
- **Managed Swarm worker** — use the [per-node socket volume setup](/resources/platforms/security#host-updates).

This example uses Ubuntu 24.04 or Debian 12 with systemd and the standard Citadel containers. Run the host steps on the machine that runs the Docker daemon. With Docker Desktop, PackageKit in a WSL distribution reports packages for that distribution, while the daemon runs in Docker Desktop's VM. Use a native Linux Docker host to test end to end.

## 1. Check PackageKit on the Docker host

```bash
sudo apt-get update
sudo apt-get install packagekit packagekit-tools xdg-dbus-proxy
pkcon get-updates
```

Continue once the command lists available packages or reports that no updates are available. If it reports a backend or repository error, check `journalctl -u packagekit.service -b` on this host first.

## 2. Expose a filtered D-Bus socket

Run the proxy under the numeric UID the collector uses inside its container. The published Core drops privileges to UID **65532**. On a Core host, check `getent passwd 65532`. If the UID is unused, create a dedicated account for it. If it already belongs to a different service, review the identity mapping before proceeding.

```bash
sudo useradd --system --uid 65532 --no-create-home --shell /usr/sbin/nologin citadel-packagekit
```

PackageKit may require authorization to refresh repository metadata without an interactive login. For this dedicated Core account, save the following as `/etc/polkit-1/rules.d/49-citadel-packagekit.rules`, owned by root. On a host running the standard rootful Agent, skip the account and polkit steps and use `User=root` in the unit below.

```js
polkit.addRule(function(action, subject) {
    if (subject.user === "citadel-packagekit" &&
        action.id === "org.freedesktop.packagekit.system-sources-refresh") {
        return polkit.Result.YES;
    }
});
```

The following rootful service creates a private socket at `/run/citadel-packagekit/bus`. It allows Citadel to create a PackageKit transaction, set its hints, refresh metadata, query candidates, and receive change notifications. A read-only Docker mount controls filesystem writes. The proxy's method filter controls what the client can ask PackageKit to do. [D-Bus proxy filtering rules](https://manpages.debian.org/bookworm/xdg-dbus-proxy/xdg-dbus-proxy.1.en.html)

Save this as `/etc/systemd/system/citadel-packagekit-proxy.service` on the host.

```ini
[Unit]
Description=PackageKit monitoring socket for Citadel
Requires=dbus.socket
After=dbus.socket

[Service]
User=citadel-packagekit
RuntimeDirectory=citadel-packagekit
RuntimeDirectoryMode=0700
RuntimeDirectoryPreserve=restart
UMask=0077
ExecStart=/usr/bin/xdg-dbus-proxy unix:path=/run/dbus/system_bus_socket /run/citadel-packagekit/bus \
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

Start the service and check that its socket exists.

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now citadel-packagekit-proxy.service
sudo test -S /run/citadel-packagekit/bus && echo "PackageKit socket ready"
```

## 3. Connect the Core or Agent

**Local Platform.** The published Compose installation already mounts the Docker host at `/host`. Plan for a brief Core restart. Check that no update or recovery is active and save a private copy of the original installer inputs. Set this variable once in the installation's `.env`. Use the original directory, project and ordered Compose files. Verify that the local image tag still identifies the installed Core image before recreating it.

```dotenv
CITADEL_PACKAGEKIT_DBUS_ADDRESS=unix:path=/host/run/citadel-packagekit/bus
```

```bash
docker compose config --quiet
docker compose up -d --no-deps --no-build --pull never --wait server
docker compose exec -T --user 65532:0 server sh -c 'test -S /host/run/citadel-packagekit/bus && echo "Socket visible"'
```

If this installation is already registered for in-app updates, [refresh and verify registration](/operations/upgrade-and-rollback#refresh-an-existing-registration) after changing `.env`. The update checks compare the running Core and installer files with the saved registration.

**Direct or Edge Agent.** Configure the Agent on the remote Docker host. Add these options before the image name in its existing `docker run` command, then recreate the Agent with its existing connection settings, identity, and volumes.

```bash
--mount type=bind,src=/run/citadel-packagekit,dst=/run/citadel-packagekit,readonly \
--env CITADEL_PACKAGEKIT_DBUS_ADDRESS=unix:path=/run/citadel-packagekit/bus
```

For managed Swarm node Agents, use the [per-node socket volume setup](/resources/platforms/security#host-updates). Each worker reports its own host.

## 4. Verify the result in Citadel

Open **Platforms → your Platform → Security → Host updates**. The first check starts automatically. With Platform Write permission, you can also select **Check again** on an online Platform. Requests made during the one-minute cooldown are combined into one check.

Wait for **Up to date** or a count of available updates **and** a **Last successful check** time after setup. **Last known** can retain an earlier timestamp after a failure. **Up to date** means the check succeeded and found no available updates. Packages marked **Security** are security updates reported by PackageKit.

| Panel message | What to check |
| --- | --- |
| **No package check recorded** | Verify that PackageKit is installed on the Docker host. Check that Core or the Agent has the configured socket address and can reach the proxy. |
| **PackageKit check failed** | Run `pkcon get-updates` on the host. If that works, check the proxy service and socket permissions. Citadel cannot tell from a failed check alone whether PackageKit is missing. |
| **Host unreachable** | Restore the platform or node connection before retrying. |
| **Node inventory is out of date** | Check the node’s last successful reconciliation. A reachable worker can still have stale inventory. |
| **The node Agent is incompatible** | Update the node Agent to the version that matches Core. |
| **Last known** | The previous result may be stale. Check connectivity, repository access and the logs for `packagekit.service` and `citadel-packagekit-proxy.service`. Citadel keeps the previous package list until a new check succeeds. |
