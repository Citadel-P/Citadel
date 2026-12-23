---
title: "Manage Docker infrastructure across multiple locations"
description: "Connect a local Docker host, a cloud VPS and a server behind a router to one Citadel Core. Compare capacity, roll out changes one location at a time and monitor each Stack."
---

Your development machine is on the desk next to you. Your public services
run on a VPS. A third Docker host sits behind an office router where you
can't open an inbound port.

You want to see all three from one place and decide when each gets an
update. With one Citadel Core and a separate Platform for each Docker
engine, you can try a change locally, check its impact and roll it out
to the other locations when you're ready.

**Community** includes all three connectors, monitoring, manual deployments
and built-in alerts. **Team** adds continuous Stack drift monitoring and
the option to share access to a specific Stack.

## Three servers, one Citadel Core

The example uses an administrator account and three Docker Standalone
hosts. The choice of connector comes down to which side can open the
connection.

```mermaid
flowchart LR
    accTitle: Three Docker hosts connected to one Citadel Core
    accDescr: Core uses the local Docker socket on dev-local and connects to the Agent on prod-vps. The Edge Agent on branch-office opens an outbound connection to Core.
    Branch[branch-office] -->|Edge Agent| Core[Citadel Core]
    Core -->|Docker socket| Dev[dev-local]
    Core -->|Direct Agent| VPS[prod-vps]
```

| Platform | Connector | Why it fits |
| --- | --- | --- |
| `dev-local` | [Local Docker socket](/getting-started/first-platform#connect-local-docker) | Core runs on this host. |
| `prod-vps` | [Direct Agent](/operations/agent) | Core can reach a restricted HTTPS listener on the VPS. |
| `branch-office` | [Edge Agent](/operations/edge-agent) | The office allows outbound connections. The Agent opens a connection to Core without an inbound port at the branch. |

Core runs on `dev-local` in this example. That machine needs to stay on
for remote monitoring, so an always-on server is a better home for Core
if you shut down your development machine each evening.

The VPS exposes a [TLS-enabled Agent](/operations/tls-and-secure-agent-transport#secure-a-regular-agent)
to Core. At the office, the Edge Agent connects out to Core's
[Edge gRPC endpoint](/operations/edge-agent#production-grpc-endpoint)
over HTTPS. The office must be able to reach the advertised gRPC address
over HTTP/2. If Core is behind a router, a browser session on `dev-local`
alone doesn't establish that path. Set `CITADEL_EDGE_PUBLIC_GRPC_URL` to
the reachable endpoint before enrolling the office Agent.

In **Platforms**, check that all three hosts are **Online** and that the
connector and Docker inventory on each card match the intended machine.

## A daily view of capacity

You keep `prod-vps` pinned at the top of **Platforms**.
[Tags](/guides/resource-tags) distinguish **Production**, **Office** and
**Development**. Sorting by CPU or RAM makes a busy host easy to spot.
The list gives you current usage. Before placing another workload on
a host, its **Stats** tab shows how much headroom it has during busy hours.

![Citadel Platforms with prod-vps pinned above branch-office and dev-local, showing tags, connectors and host usage](../../../public/screenshots/fleet-platforms.png)
![Citadel Platforms with prod-vps pinned above branch-office and dev-local, showing tags, connectors and host usage](../../../public/screenshots/fleet-platforms-dark.png)

For example, a disk chart spikes around 11:40 on the Platform below.
**Disk I/O** shows a burst of reads while **Disk Usage** stays nearly
flat. That distinction matters when you're deciding whether to increase
storage or investigate what was running at that time.

![Platform statistics showing a burst of disk reads with nearly flat filesystem usage](../../../public/screenshots/platform-stats.png)
![Platform statistics showing a burst of disk reads with nearly flat filesystem usage](../../../public/screenshots/platform-stats-dark.png)

For a fair comparison, use [the same time range](/operations/platform-monitoring#choose-a-time-range)
on each host. **Yesterday** gives you a complete day. A shorter range
around a peak shows detail that longer averages can hide. Chart times use
your browser's time zone, even when the hosts are in different locations.

## One Compose project per location

Suppose each site runs a small internal website. The service is called
`site` everywhere, but each [Web Editor Stack](/resources/stacks/web-editor)
has its own Platform, configuration and release history. The Stacks can
share a Compose file without sharing a deployment schedule. For a private
rehearsal, the [sample Stack](#optional-http-checks-in-the-example) below
includes an internal site and a local HTTP monitor.

Create a separate Stack on each Platform. Choose **Web Editor**, copy
the same reviewed `compose.yml` into **Files**, select **Docker Hub** and
set **Auto Update** to **Notify Only**. Save and deploy each Stack in
the order below.

| Platform | Role in a rollout | What you check |
| --- | --- | --- |
| `dev-local` | Try the change first | Service logs, a request to the site and container resource usage |
| `branch-office` | Update during a quiet period at the office | The site answers from the office monitor |
| `prod-vps` | Apply the reviewed change in the production window | Local HTTP and host capacity, plus the public URL if you publish one |

The sequence is a choice you make for these three Stacks. Deploying
one Stack leaves the others on their current releases.

### A routine image update

Each Stack uses Docker Hub. For a service tracking a tag such as
`nginx:alpine`, **Notify Only** lets Citadel report a new image while you
choose when to apply it. The **Updates available** filter on **Stacks**
combines with a Platform filter so you can review one location at a time.

A tag can point to a different build by the time the production window
opens. When the exact build matters, record the digest tested in development
and use that digest in each Compose file on compatible hosts. A pinned
image then needs an explicit change for the next upgrade. See
[Stack image updates](/resources/stacks/web-editor#update-behavior).

After deployment, the **Services** tab shows the containers for that
location. The [container statistics](/resources/docker/containers#inspect-a-container)
help explain a change in host CPU or memory, and **Activities** gives you
the time of the deployment to compare with the charts.

## Monitoring each location

A Platform reading tells you whether Core has a current view of Docker.
The Stack describes the services you expect to be running. A separate
HTTP request answers a third question. Can someone at that location
actually use the application?

In **Configuration → Alert Rules**, a [notification channel](/resources/alert-rules#configure-a-seeded-system-rule)
can deliver **Platform Unreachable** events even when the dashboard is
closed. In **Community**, check [Stack drift](/resources/stacks/web-editor#drift-management)
manually. With **Team → Operational Guardrails**, each Stack can use
**Detect only** with drift alerts enabled for continuous monitoring.
You decide when to restart a service.

### Optional access for another person

If someone else helps with the branch server, **Team** and **Custom access
control** let you share its logs without granting deployment or terminal
access. You can review inherited Roles and Teams first, then
[grant Read and Logs on the branch Stack](/guides/access-control#grant-access-to-one-resource).
For several people covering the same duty, [grant access through a Team](/use-cases/team-access).
The [access check](/guides/access-control#verify-the-teammates-access) covers
both boundaries. That person should be able to read the branch logs
and should be denied access to the production Stack.

## Distinguishing host connectivity from application health

These examples come from an isolated run with three Docker engines.
The first involved the connection to the branch. The second involved
one service on the development host.

```mermaid
flowchart LR
    accTitle: Identify which connection failed
    accDescr: When a Platform is offline but the website still responds, check the Agent connection. When Docker is reachable but HTTP requests fail, inspect the service and its logs.
    Agent[Platform offline] --> Fresh[Fresh HTTP success]
    Fresh --> Transport[Check Agent connection]
    Host[Platform online] --> Failed[HTTP check failed]
    Failed --> Service[Inspect service and logs]
```

### The office website stays available

The built-in **Platform Unreachable** rule names `branch-office` as the
affected Platform. Both other hosts still report fresh readings. You
open the event in **Alerts**, check the time and select **Acknowledge**
to mark the alert as under investigation.

![Active critical Platform Unreachable alert targeting branch-office](../../../public/screenshots/fleet-alert.png)
![Active critical Platform Unreachable alert targeting branch-office](../../../public/screenshots/fleet-alert-dark.png)

| Time at the branch | Observation |
| --- | --- |
| 16:38:04 | The Edge Agent stops. |
| 16:38:17 | Citadel records **Platform Unreachable**. |
| 16:38:52 | The website responds to a local request with HTTP 200. |
| 16:39:07 | After the Agent restarts, Citadel resolves the alert. |

These times come from one isolated run. The HTTP response confirms that the
site answered inside the branch Docker network. The sample site has no
published port. For an application with a published URL, a request from
a branch workstation also tests the path through the office network.

From the branch console, `docker ps -a --filter name=edge-agent` shows
the stopped Agent. After checking its logs and ruling out maintenance,
you start the existing container. It [reconnects with its saved identity](/operations/edge-agent#reconnects).
The same website container keeps running throughout.

### The development host stays online

On `dev-local`, a website check fails while the Platform still reports
fresh metrics. A manual drift check or a **Stack Drift Detected** alert
can reveal differences between the Compose file and the running services.
In **Services**, `site` has exited.
The logs and **Activities** help rule out an intentional maintenance stop.
In this case, someone had stopped the container outside Citadel. Starting
it again restores HTTP responses. The next drift check confirms the fix.

If both signals disappear, a separate network or host console can help.
A monitor on the affected host can lose power along with the application.

## Optional HTTP checks in the example

An existing endpoint check or a request from a workstation can supply the
HTTP result. The isolated setup used [Uptime Kuma](https://github.com/louislam/uptime-kuma)
to keep a timestamped history. The Stacks were named `kuma-dev`,
`kuma-prod` and `kuma-branch`. Each paired a monitor with a small internal
site on the same Compose network. Each host needs port 3001 free on
loopback. This is an internal check. To measure availability from outside
the host, use a separate monitor against a published URL.

```yaml
services:
  kuma:
    image: louislam/uptime-kuma:2
    restart: unless-stopped
    security_opt:
      - no-new-privileges:true
    ports:
      - "127.0.0.1:3001:3001"
    volumes:
      - kuma_data:/app/data
  site:
    image: nginx:alpine
    restart: unless-stopped
    security_opt:
      - no-new-privileges:true
volumes:
  kuma_data:
```

The example website is reachable only inside the Compose network. Kuma
resolves `site` through [Compose service discovery](https://docs.docker.com/compose/how-tos/networking/).
For an existing application, use an address reachable from the monitor
that exercises the part of the service users rely on.

Each Kuma instance stores its own configuration and history in
`/app/data`. Its dashboard [binds to the host's loopback address](https://docs.docker.com/engine/network/port-publishing/).
With SSH access to the host, you can use a tunnel like this one
and open `http://127.0.0.1:13001` locally.

```bash
ssh -N -L 127.0.0.1:13001:127.0.0.1:3001 operator@dev.example.com
```

Repeat the tunnel with the relevant hostname for each location, closing
the earlier tunnel before reusing local port 13001. The example uses
SQLite and a separate Kuma administrator account at each location.
Under **Add New Monitor**, the **Local site** check uses
**HTTP(s)**, the URL `http://site/` and a 60-second interval.

![Uptime Kuma checking http://site/ every 60 seconds with status Up](../../../public/screenshots/fleet-kuma.png)
![Uptime Kuma checking http://site/ every 60 seconds with status Up](../../../public/screenshots/fleet-kuma-dark.png)

The development site's history shows the failed request between two
successful ones. The timestamps help you compare the interruption
with Citadel's record of the stopped container.

![Kuma monitor history showing a failed HTTP check between two successful checks](../../../public/screenshots/fleet-history.png)
![Kuma monitor history showing a failed HTTP check between two successful checks](../../../public/screenshots/fleet-history-dark.png)
