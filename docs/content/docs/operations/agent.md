---
title: "Regular Agent"
description: "Connect a Docker host to Citadel through the regular Agent."
---

The regular Agent is the **Agent** connector in the Platform form. It is also
called a Direct or inbound Agent: Core initiates the connection to the Agent
on the Docker host. This connection type is separate from Core's TLS mode.

Use the regular Agent when:

* Citadel Core can reach the Docker host over the network.
* Opening an inbound port on the Docker host is acceptable.
* You want Citadel Core to initiate requests directly to the Agent.

Use an **Edge Agent** instead when the Docker host is behind NAT, protected by a restrictive firewall, or located on a network where opening an inbound port is not practical.

## Connect a remote Docker host

1. Open **Platforms**, select **Add Platform**, and choose the host's platform type.
2. Select **Agent** under **Connector**.
3. Copy the **Docker Command** from **Agent Setup** and run it on that Docker host.
4. Enter the reachable **Agent Address**, usually `http://HOST:9000` on a trusted private network.
5. Select **Create Platform** and wait for the Platform to come online.

Core must reach this address from inside its container. For a public or untrusted
network, configure TLS using the guide below. Do not use Core's `localhost` as the
address of another machine. The generated command selects the expected Agent image.

## How it works

The regular Agent runs on the Docker host and listens for requests from Citadel Core.

Citadel Core signs every Agent request using its private signing key. The Agent validates the signature using the public key provided through the `CITADEL_CORE_PUBLIC_KEY` environment variable.

The private key remains on Citadel Core and must never be copied to an Agent. Agents receive only the corresponding public key.

> Request signing authenticates Citadel Core and protects requests from
> tampering. It does not encrypt network traffic. Certificates are optional.
> Use a private network for the default HTTP setup, or enable TLS when the
> connection crosses an untrusted network.

For production Core and Agent TLS configuration, including private certificate
authorities, see [TLS and secure Agent transport](/operations/tls-and-secure-agent-transport).

By default, Core accepts authenticated HTTP connections to regular Agents.
HTTP does not protect response integrity or traffic confidentiality, so use it
only on a trusted private network or VPN. Check the
[Direct Agent HTTPS policy](/operations/tls-and-secure-agent-transport#secure-a-regular-agent)
before configuring addresses.

Citadel permits only one Platform record for each Docker daemon. Creating or
editing a regular Agent platform is rejected when that Docker engine is already
registered through Local, regular Agent, or Edge Agent access. Keep one
connection method for each Docker engine.

## Requirements

Before installing the Agent, confirm that the Docker host has:

* Docker installed and running.
* Access to `/var/run/docker.sock`.
* A network address reachable from Citadel Core.
* An inbound port available for the Agent. The default is `9000`.

Use the matching current Core, Agent, and frontend build. Citadel generates the installation command using the expected image tag.

In the examples below, replace `AGENT_IMAGE` with the complete image address
shown by your installation, and `...` with its current public key or enrollment
token. Copy the generated command when available; example placeholders are not
released versions or usable credentials.

## Docker Swarm

For a Docker Swarm Platform, install the regular Agent on the manager endpoint
registered with Citadel. That Agent is the current control-plane connection for
cluster inventory and mutations, and its node-local Docker pages describe that
manager.

Do not deploy the same regular Agent endpoint as a load-balanced global Swarm
Service. Citadel sends each request to one Platform address and cannot use a
load-balanced response to identify or aggregate every Node reliably.

Citadel keeps this regular manager Agent as the control plane. From the Swarm
Platform page, an administrator can explicitly install a Citadel System global
Docker Service on eligible Nodes not already covered by it. Those satellite
tasks use the same Agent runtime in a restricted outbound `swarm-node` profile;
regular Agent mode is not the satellite transport. They expose no inbound
management port and do not replace the manager Agent.

Once installed, Citadel aggregates current Containers and routes worker Task
inspect, logs, statistics, and Terminal through the
owning Node's authenticated satellite session. Covered Nodes also contribute
Images, Volumes, and local Networks, with each resource retaining its Node identity.

Change Task lifecycle through the owning Service or Stack; direct start, stop,
and restart actions on individual Tasks are not available.

## Builds

Regular Agent platforms can run Citadel build projects.

For builds, Citadel Core resolves the configured Git repository and branch, packages the selected build context, and sends that archive to the Agent. The Agent streams the archive to its local Docker daemon and pushes the configured image tags to the selected registry.

Keep build contexts small. Core's current archive step is limited to **12 MiB**
and does not apply `.dockerignore`, before transfer through the 16 MiB Agent
envelope. Use a narrow context and keep its Dockerfile inside that directory;
see [Build Context Size](/resources/builds#build-context-size).

The Agent version should be updated together with Citadel Core when build protocol fields change.

## Self-managed Build Pool Agent

A Build Pool runs builds on a dedicated host without registering it as an
application Platform. Save the pool, then use its generated setup command.

### Inbound build Agent

Choose **Inbound Agent endpoint** when Core can reach the builder. See
[inbound Build Pool setup](/resources/build-pools#inbound-agent-endpoint) for
installation and networking examples.

### Edge build Agent

Choose **Edge Agent** when the builder must connect outbound. Generate its
enrollment command from the saved pool, preserving the identity data volume.
See [Edge Build Pool setup](/resources/build-pools#edge-agent).

## Create the platform

In Citadel, open:

```text
Platforms → Add platform
```

Configure the platform:

* **Connection:** `Agent`
* **Name:** A clear name identifying the Docker host
* **Agent address:** The URL Citadel Core will use to reach the Agent
* **Tags:** Optional tags for filtering and grouping resources

Example Agent address for the default setup:

```text
http://docker-host.internal.example:9000
```

When `Agent` is selected, Citadel displays an **Agent setup** section containing:

* The Citadel Core public key
* A Docker installation command with its unique Agent ID already filled in
* The expected Agent image version

Run the generated installation command on the Docker host, then save the platform.

> The image and public key shown by Citadel are authoritative.
> The examples below are illustrative.

If Core is configured to require secure Agent transport, Citadel presents a
TLS command template instead. Replace its certificate path placeholders before
running it because Citadel cannot know the TLS file paths on the remote host.

## Install with Docker

Copy the generated Docker command from Citadel and run it on the Docker host.

It will look similar to:

```bash
docker run -d \
  --name citadel-agent \
  --restart=always \
  --label com.citadel.system=true \
  --label com.citadel.system-role=agent \
  -p 9000:9000 \
  -v /var/run/docker.sock:/var/run/docker.sock \
  -v /:/host:ro \
  -v /srv/citadel/stacks:/mnt/stack-roots/default:rw \
  -e 'CITADEL_STACK_HOST_ROOTS=[{"id":"default","hostPath":"/srv/citadel/stacks","executorPath":"/mnt/stack-roots/default","access":"readWrite"}]' \
  -e CITADEL_CORE_PUBLIC_KEY="..." \
  -e CITADEL_AGENT_ID="<generated-agent-id>" \
  AGENT_IMAGE
```

Regular Agent mode is the default. Do not set:

```text
CITADEL_AGENT_MODE=edge
```

That setting is reserved for Edge Agents.

After the container starts, return to Citadel and save the platform. Citadel will validate the connection and Agent authentication.

### Restrict the published port

The following option publishes port `9000` on every host interface:

```bash
-p 9000:9000
```

When possible, bind the Agent only to the interface reachable from Citadel Core:

```bash
-p 192.168.1.25:9000:9000
```

You can also restrict access using the host firewall so that only Citadel Core can connect to the Agent port.

## Install with Docker Compose

The Agent can also be managed using Docker Compose.

Use the public key and image tag displayed by Citadel:

```yaml
services:
  citadel-agent:
    image: AGENT_IMAGE
    container_name: citadel-agent
    restart: always
    labels:
      com.citadel.system: "true"
      com.citadel.system-role: "agent"
    ports:
      - "9000:9000"
    environment:
      CITADEL_STACK_HOST_ROOTS: '[{"id":"default","hostPath":"/srv/citadel/stacks","executorPath":"/mnt/stack-roots/default","access":"readWrite"}]'
      CITADEL_CORE_PUBLIC_KEY: "..."
      CITADEL_AGENT_ID: "<generated-agent-id>"
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
      - /:/host:ro
      - /srv/citadel/stacks:/mnt/stack-roots/default:rw
```

The dedicated writable bind enables [Host files](/resources/stacks/host-files)
on Linux Standalone. Use a trusted directory. Omit that bind and its
`CITADEL_STACK_HOST_ROOTS` setting if you do not need file management.

The read-only `/host` bind lets the Agent report the capacity of the filesystem
containing Docker's configured data root. It exposes host paths to the trusted
Agent process but does not allow writes through the mount. Removing it disables
only disk metrics. Include this mount when configuring the Agent container.
For ZFS, the metric represents the mounted dataset or filesystem, not total pool
allocation.

Start the Agent:

```bash
docker compose up -d
```

Citadel displays the Agent container as **System** on the remote Platform. It
remains available for inspection, logs, terminal access, and resource
statistics, but Citadel blocks lifecycle and delete actions that could sever
the Platform connection. Manage the Agent from its Docker host and include
the system labels in custom installation commands.

Then configure the address that Citadel Core can use to reach it:

```text
http://docker-host.internal.example:9000
```

## Configure the Agent address

The Agent address must be reachable from **Citadel Core**, not only from your browser or workstation.

Depending on your network, you can use:

* A private LAN IP address
* A DNS hostname
* A Docker network service name
* A direct HTTP or HTTPS Agent address

Examples:

```text
http://192.168.1.25:9000
```

```text
http://docker-host.internal.example:9000
```

```text
http://citadel-agent:9000
```

The Docker service name can be used when Citadel Core and the Agent are attached to the same Docker network.

When optional TLS is enabled, each hostname or IP must be covered by the Agent
certificate. Set `CITADEL_CORE_AGENT_ALLOW_INSECURE=false` on Core to reject HTTP
Agent addresses.

Avoid using `localhost` unless Citadel Core and the Agent share the same network namespace. In most containerized installations, `localhost` from Citadel Core refers to the Core container itself—not the Agent host.

## Verify the Agent

Confirm that the Agent container is running:

```bash
docker ps --filter name=citadel-agent
```

Review its logs:

```bash
docker logs citadel-agent
```

Then save the platform in Citadel. The save operation validates that:

* The Agent address is reachable.
* The Agent is running in regular mode.
* The Agent accepts requests signed by Citadel Core.
* The Agent can communicate with the Docker daemon.

## Prepare to replace an Agent

Before rotating the signing key or manually updating an image, schedule a
maintenance window. Wait for active work and any central Agent update or recovery
to finish. Make sure you have access to the Docker host even if the Agent goes offline.

1. Save the original `docker run` command or Compose configuration securely. Record
   the current image digest and keep the image available for recovery.
2. Prepare a copy for each affected Agent. Keep its own `CITADEL_AGENT_ID`, labels,
   restart policy, network, restricted port binding, Docker socket and host mounts.
   Preserve any rootless paths, TLS files, PackageKit socket and environment settings.
3. Compare the copy with the running container before stopping it. If needed, review
   `docker inspect citadel-agent` privately on the host. Its output can contain secrets.

Use **Agent Setup** to obtain the specific value you need. The generated install
command publishes port `9000` on all interfaces and uses default mount paths.
Pasting it over an existing deployment can change who can connect or which
Docker daemon the Agent controls.

## Rotate the signing key

Citadel Core uses its signing key to authenticate requests sent to regular Agents.

Rotation affects **every regular Agent connected to that Citadel Core instance**,
including inbound Build Pool Agents. The key is shared across those connections.

The public key stored in `CITADEL_CORE_PUBLIC_KEY` is not confidential. Rotate the key when:

* The Citadel Core private key may have been compromised.
* The private key was copied or exposed accidentally.
* Your security policy requires periodic key rotation.
* You are intentionally replacing the Core signing identity.

### Rotation procedure

[Prepare every regular Agent](#prepare-to-replace-an-agent) before confirming.
Open an Agent platform form and select:

```text
Agent setup → Rotate key
```

Confirm the action by typing:

```text
rotate
```

After rotation:

* Citadel Core immediately signs requests using the new private key.
* Existing regular Agents still contain the previous public key.
* Those Agents reject new Core requests until their configuration is updated.
* Edge Agents are not affected by this signing-key rotation.

> Rotation causes an immediate interruption for regular Agents. Perform it during a maintenance window and update all Agents promptly.

Copy the new public key from **Agent Setup**. Change only
`CITADEL_CORE_PUBLIC_KEY` in each prepared configuration, then
[recreate and verify each Agent](#recreate-and-verify-the-agent). Restoring the
old public key will leave the Agent unable to authenticate Core.

## Update the Agent image

After updating Citadel Core, use **Administration → Updates → Config → Available updates**
for eligible installations. See [central Agent updates](/operations/upgrade-and-rollback#update-agents).
If the Agent shows **Manual update required**, use the matching image version
displayed in the platform setup instructions and follow the procedure below.

[Prepare the replacement](#prepare-to-replace-an-agent) and change only the
image reference. Pull the matching image before stopping the Agent. For a
standalone container use `docker pull` with that full reference. For Compose,
run `docker compose pull citadel-agent` with your original project and files.

## Recreate and verify the Agent

Use the original Docker context. The examples assume the container and Compose
service are named `citadel-agent`. Substitute your own names where necessary.

**Docker run** — When the replacement command is ready, stop and remove the
old container. Run your prepared command immediately afterward.

```bash
docker stop citadel-agent && docker rm citadel-agent
```

**Docker Compose** — Apply the prepared settings to just the Agent service,
keeping the original project and ordered files.

```bash
docker compose up -d --no-deps citadel-agent
```

Check the image and port bindings, then [verify the Agent](#verify-the-agent).
Confirm the Platform comes online or the inbound Build Pool Agent reconnects.

```bash
docker inspect citadel-agent --format '{{.Config.Image}} {{json .HostConfig.PortBindings}}'
```

If the replacement fails, inspect its logs and compare its settings with your
saved configuration. Recreate it from the saved configuration with Core's
**current** public key. If the image must be rolled back, restore a matching
[Core and Agent release](/operations/upgrade-and-rollback#rollback) together.

## Troubleshooting

For **Request expired**, synchronize the Core and Agent host clocks using their
normal time service. Signed Direct requests allow 60 seconds of clock skew.
Correct host time before retrying; replacing signing keys does not repair clocks.

### Connection refused

Citadel Core cannot establish a network connection to the Agent.

Check that:

* The Agent container is running.
* Port `9000` is published or otherwise reachable.
* The Agent address contains the correct hostname and port.
* The host firewall allows connections from Citadel Core.
* Citadel Core can route traffic to the Docker host.

Inspect the container:

```bash
docker ps --filter name=citadel-agent
docker logs citadel-agent
```

### Request is unauthenticated

The Agent cannot validate the request signature from Citadel Core.

This usually means:

* `CITADEL_CORE_PUBLIC_KEY` contains the wrong public key.
* The Core signing key was rotated.
* The Agent was configured using setup information from another Citadel Core instance.
* The public key value was truncated or incorrectly escaped.

Copy only the current public key from **Agent Setup** into the existing configuration,
then [recreate and verify the Agent](#recreate-and-verify-the-agent).

### Platform save fails

Citadel validates the Agent while saving an Agent platform.

Confirm that:

* The Agent address is reachable from Citadel Core.
* The Agent container is running.
* The Agent is running in regular mode.
* The Agent, Core, and frontend use the matching current build.
* `CITADEL_CORE_PUBLIC_KEY` matches the current Citadel Core signing key.

### Docker operations fail

Confirm that the Docker socket is mounted:

```text
/var/run/docker.sock:/var/run/docker.sock
```

Also confirm that:

* Docker is running on the host.
* The socket exists at `/var/run/docker.sock`.
* The Agent process has permission to access the socket.

### Agent starts in Edge mode

Remove the following environment variable from the container configuration:

```text
CITADEL_AGENT_MODE=edge
```

Regular Agent mode is used automatically when no Agent mode is specified.

### Agent version does not match Core

Follow [Update the Agent image](#update-the-agent-image) to install the version that matches Core.

## Security recommendations

* Protect the Citadel Core data directory. It contains the private signing key.
* Do not copy the private signing key to an Agent.
* The public key is safe to distribute, but its integrity must be preserved.
* Treat access to `/var/run/docker.sock` as privileged host access.
* Do not run untrusted workloads inside the Agent container.
* Restrict the Agent port so that only Citadel Core can reach it.
* Do not expose the Agent directly to the public internet.
* Use a private network, VPN, or TLS when traffic crosses an untrusted network.
* Keep Citadel Core and Agent versions aligned.
* Rotate the signing key immediately if the Core private key may have been compromised.

For the supported direct TLS setup and private-CA trust, see
[TLS and secure Agent transport](/operations/tls-and-secure-agent-transport).

Keep `CITADEL_AGENT_ID` from the generated command when restarting an Agent or
changing its address. Use a separate setup command for each Platform or Build
Pool. Edge Agents use enrollment instead.
