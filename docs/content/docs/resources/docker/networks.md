---
title: "Networks"
description: "Create Docker networks, connect managed workloads, and inspect network usage."
---

Open a **Platform**, select **Docker Resources**, and choose **Networks** to inspect or create Docker networks.
Containers use networks to communicate; publishing a container port separately
makes that port reachable through the Docker host.

## Browse networks

Search by network, driver, subnet, Node, or known workload name. Use **Driver**,
**Scope**, and **Usage** filters to narrow the list, and **Columns** to choose
visible details. Turn off **Show system networks** to hide Docker's built-in networks.

Select **Used by** to sort by the count shown for each network. Depending on the
available information, this can be connected containers, observed services, or
saved references. Labels without a count, such as **In use** and **Unknown**,
stay after the numeric results.

Select a network to see its addresses, connected containers, and configured
workloads. **Configured workloads** shows saved references even when a workload
is stopped. The open sheet refreshes when those references change in the list.
Unresolved references, including some Git-backed external networks, may be missing.

**In use** includes Docker-reported usage even when attachment details are
unavailable. **Has visible attachments** requires visible attachment evidence;
**Unknown** includes stale observations. **No reported use** does not prove a
network is safe to delete. Swarm results can cover only part of the cluster.

## Explore connections

Select a network, or choose **View connections** on a Deployment, Stack, or
Swarm Service. Use **Maximize network sheet** for a larger view. Platform Read
access is required, and only workloads you can read are shown. Full container
inspection requires **Inspect** permission separately.

In this example, selecting `storefront_backend` highlights the API, Redis and
PostgreSQL. The reverse proxy and web app have no direct attachment to that network.

![Expanded Storefront Stack with frontend, application and backend networks and IP addresses for the three backend containers](../../../../public/screenshots/network-map.png)

- Select a resource for details, or expand a Stack to see its containers.
- Use **Map selection** to search or navigate with the keyboard.
- Solid lines show reported attachments. Dashed lines show configured use or
  unconfirmed attachments; they do not prove an active connection.
- **Map options** controls configured references and layout. Use zoom and
  **Fit view** to navigate.
- **Explore connections** on a container shows its networks, addresses, aliases,
  and published ports. Host, none, and shared-namespace modes may have no graph.

The diagram updates while open. It displays up to 50 relationships, and workload
search lists up to 500 accessible containers. Partial or stale results are marked;
open a container directly if it is absent from the search selection.

The map shows Docker relationships, not a connectivity test. Configured networks
can remain visible for stopped containers or Services scaled to zero. It does not
verify application reachability or VPN status.

## Create a network

You need an online Platform and permission to create networks.

1. Select **Add Network** and enter a name, such as `app-network`.
2. For Docker Standalone, keep **Bridge** for a typical application network.
3. Leave address allocation at its defaults unless you need a particular subnet
   or gateway. If you specify a subnet, avoid overlap with existing networks.
4. Select **Create Network** and check that the network appears in the list.

On Swarm, choose **Swarm** scope and **Overlay** for a cluster network. **Local manager**
scope creates a network only on the connected manager. Enable **Attachable**
when standalone containers also need to join an overlay network.

## Use the network

For a Deployment, select the network in its configuration, save, and deploy or
redeploy. Creating the network alone does not attach an existing container.

For a Stack, Compose can create its own networks. To use the network you created
above, declare it as external and attach the service:

```yaml
services:
  web:
    image: nginx:alpine
    networks:
      - app-network

networks:
  app-network:
    external: true
```

This example joins a network without publishing a host port. Add a port mapping
or connect your reverse proxy when the application needs access from outside it.

## Inspect or remove a network

Expand **Network overview** for the driver, scope, and address summary.
The sections below show visible attachments and the full address allocation.
Select **View connections** next to **Visible attachments** to open the network map.
If applications cannot communicate, check that they share the intended network
and use the application's container port.

**Delete** is unavailable for system networks, Stack-owned networks, networks in use,
visible explicit network references or service memberships, and Node-specific network inventory.
Remove explicit references and redeploy affected workloads before deleting an unused
network. For Swarm, also check Service attachments.

**Owning stack** identifies a visible Stack whose ID matches the network’s
ownership label. This includes the default network that Compose creates
implicitly. Manage that network through its Stack.

**Matching Compose projects** lists Stacks that share the project name.
A name match alone does not establish ownership or use. **Compose project only**
means Citadel checked the saved configurations and found no other dependency.

**Orphaned Compose network** means the original Stack is gone and Citadel
found no remaining owner or blocking reference. This can happen when you
recreate a Stack with the same name on Docker Standalone. Check the network
ID and labels, then select **Delete** and retry **Apply** on the new Stack.
Citadel rechecks ownership and usage before deletion.

**Protected stack network** and **Protected Compose network** mean Citadel
cannot confirm that removal is safe. On Docker Standalone, Citadel checks
local Compose networks even when they have no Citadel owner label. Another
project can use the network as an external network, so the check covers all
saved workloads on the Platform, including those you cannot see.

Citadel resolves YAML merges and checks both named networks and service
settings such as `network_mode: counter_default`. For service network modes
and Deployment networks, an exact local network name takes priority over
a short Docker ID. For example, if a network is named `db`, a reference to
`db` protects that network. Without an exact name match, Citadel protects
every local network whose ID starts with the supplied short ID.
Compose external network names use exact matching. Citadel recognizes
`external: yes` and `external: on`. Use `external: true` in new Compose files
to avoid Docker Compose warnings.

Cleanup stays disabled when Citadel cannot check all network references.
This includes Git-backed Stacks, Compose files that use `include` or
`extends.file` to load another file, and unresolved variables in network
names or modes. The scan is limited to 2,000 workloads and 4 MiB of Compose
content.

Stopped containers can still use a local Compose network even when Docker
reports no active connections. If Docker omits the network ID, Citadel
protects every network with the configured name. Check the network ID and
labels before removing it. You can delete the Stack first and review any
remaining network separately.

Citadel's network form creates networks; it does not edit an existing network's
configuration. Create a replacement when its settings need to change.
