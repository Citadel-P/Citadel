---
title: "Set up host update monitoring"
description: "Connect PackageKit on a Linux Docker host to Citadel and verify the result in Platform Security."
---

Citadel shows available OS updates under **Platforms → your Platform → Security → Host updates**. It refreshes package metadata and lists candidates. Install updates separately with the host's package manager.

## Choose the Docker setup

Run these steps on the **Docker host you want to monitor**. For a Local Platform, use the Core host. For a Direct or Edge Platform, use the Agent host. The collector must use a local Docker Unix socket. For [managed Swarm workers](/resources/platforms/security#host-updates), use the per-node socket volume instead.

Check **Security → Host & daemon → Rootless daemon**. If it says **Reported**, go to [Host updates with rootless Docker](/operations/host-package-updates-rootless). Otherwise check the same daemon from the host. For a rootful [Quick start](/getting-started/quick-start#manual) installation, use the original root shell (`sudo -i`) for Docker and Compose commands.

```bash
docker info --format '{{json .SecurityOptions}}'
```

| Docker output | Next step |
| --- | --- |
| `name=rootless` | Follow the [rootless guide](/operations/host-package-updates-rootless). |
| `name=userns` without `name=rootless` | Stop and review [Docker's UID mapping](https://docs.docker.com/engine/security/rootless/uid-gid-mapping/). The permissions below assume no remapping. |
| Neither | Continue with the rootful setup below. |

These steps assume native Linux with systemd, the standard Citadel containers and Ubuntu 24.04, Ubuntu 26.04 or Debian 12. With Docker Desktop, PackageKit inside WSL reports packages for the WSL distribution while the daemon runs in Docker Desktop's VM.

## 1. Check PackageKit on the Docker host

```bash
sudo apt-get update &&
sudo apt-get install packagekit xdg-dbus-proxy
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

Continue once the command lists available packages or reports that no updates are available. If it reports a backend or repository error, check `journalctl -u packagekit.service -b` on this host first.

## 2. Expose a filtered D-Bus socket

Choose the account for the container that checks this host. Install one proxy per host.

| Platform | Proxy account | Next step |
| --- | --- | --- |
| Local | `citadel-packagekit` (UID `65532`) | [Create or verify the Core account](#core-account). |
| Direct or Edge | `root` (UID `0`) | Skip the account and polkit steps. [Install the service](#proxy-service) with `User=root`. |

### Core account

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

### Proxy service

Use `sudoedit /etc/systemd/system/citadel-packagekit-proxy.service` to save this unit. **For an Agent, change `User=citadel-packagekit` to `User=root`.** The [proxy filter](https://manpages.debian.org/bookworm/xdg-dbus-proxy/xdg-dbus-proxy.1.en.html) limits D-Bus requests to the operations used for monitoring. Keep the filter even with a read-only mount. Never point Citadel at the unfiltered host system bus.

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

Start or restart the proxy. Wait for **PackageKit socket ready** before changing the container.

```bash
sudo systemctl daemon-reload &&
sudo systemctl enable citadel-packagekit-proxy.service &&
sudo systemctl restart citadel-packagekit-proxy.service &&
sudo timeout 10 sh -c 'until test -S /run/citadel-packagekit/bus; do sleep 0.2; done' &&
echo "PackageKit socket ready"
```

If the socket is missing, check `sudo journalctl -b -u citadel-packagekit-proxy.service` and verify the service account.

## 3. Connect the Core or Agent

Choose [Core](#local-platform) for a Local Platform or [the Agent](#direct-or-edge-agent) for a remote Platform.

### Local Platform

Plan a brief Core restart. Check that no update or recovery is active. Save private copies of `.env` and all Compose files. If you use in-app updates, [verify the previous registration](/getting-started/install#automatic-update-setup) before changing files. Resolve any earlier mismatch separately. A refresh accepts the entire configuration.

The published Compose installation already mounts the Docker host at `/host`. Set this variable once in the installation's `.env`.

```dotenv
CITADEL_PACKAGEKIT_DBUS_ADDRESS=unix:path=/host/run/citadel-packagekit/bus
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
docker compose exec -T --user 65532:0 server sh -c 'test -S /host/run/citadel-packagekit/bus && echo "Socket visible"'
```

Expect **Socket visible**. If in-app updates are registered, [refresh and verify registration](/operations/upgrade-and-rollback#refresh-an-existing-registration) now. A successful package check alone does not verify registration.

### Direct or Edge Agent

Recreate only the Agent on its Docker host. Keep its image, connection settings, mounts and identity. For an [enrolled Edge Agent](/operations/edge-agent#reconnects), preserve the original `/app/data` volume and key paths. Remove the spent enrollment token. Supplying a new token can reset the saved identity.

If the Agent already mounts `/:/host:ro`, use the existing mount. Add this option before the image name in the original `docker run` command, or set the same variable in the Agent service's Compose `environment`.

```text
--env CITADEL_PACKAGEKIT_DBUS_ADDRESS=unix:path=/host/run/citadel-packagekit/bus
```

If the Agent has **no** host root mount, expose only the proxy directory. Add these two options instead. For Compose, use the equivalent read-only bind and environment variable.

```text
--mount type=bind,src=/run/citadel-packagekit,dst=/run/citadel-packagekit,readonly \
--env CITADEL_PACKAGEKIT_DBUS_ADDRESS=unix:path=/run/citadel-packagekit/bus
```

For the directory bind, start the proxy before the Agent after a reboot. If the directory is missing, [Docker cannot start the bind mount](https://docs.docker.com/engine/storage/bind-mounts/). After recreation, substitute the Agent's container name and check the path configured above.

```bash
container=citadel-agent
docker exec "$container" sh -c 'test -S "${CITADEL_PACKAGEKIT_DBUS_ADDRESS#unix:path=}" && echo "Socket visible"'
```

## 4. Verify the result in Citadel

Open **Platforms → your Platform → Security → Host updates**. The collector checks automatically at startup and refreshes metadata every six hours. Opening the page shows the saved result. Administrators and users with Platform Write and **Manage Platform security** can select **Check again** to request a refresh while the Platform is online. Requests during the one-minute cooldown are combined.

Look for **Up to date** or an available update count **and** a **Last successful check** time after setup. **Last known** can show an earlier result after a failure. Seeing the socket inside the container only confirms that the mount is visible.

Packages marked **Security** are security updates reported by PackageKit. See [Platform security](/resources/platforms/security#host-updates) to configure alerts.

| Panel message | What to check |
| --- | --- |
| **No package check recorded** | Verify that PackageKit is installed on the Docker host. Check that Core or the Agent has the configured socket address and can reach the proxy. |
| **PackageKit check failed** | Run `pkgcli list-updates` or `pkcon get-updates` on the host, as in step 1. If that works, check the proxy service and socket permissions. Citadel cannot tell from a failed check alone whether PackageKit is missing. |
| **Host unreachable** | Restore the platform or node connection before retrying. |
| **Node inventory is out of date** | Check the node’s last successful reconciliation. A reachable worker can still have stale inventory. |
| **The node Agent is incompatible** | Update the node Agent to the version that matches Core. |
| **Last known** | The previous result may be stale. Check connectivity, repository access and the logs for `packagekit.service` and `citadel-packagekit-proxy.service`. Citadel keeps the previous package list until a new check succeeds. |
