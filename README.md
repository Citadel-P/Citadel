<p align="center">
  <img src="docs/public/logo.svg" alt="Citadel logo" width="64" height="64">
</p>

<h1 align="center">Citadel</h1>

<p align="center">
  <strong>A self-hosted management platform for Docker and Swarm.</strong>
</p>

Build images from Git, deploy containers and Compose stacks, and manage Docker Standalone and Swarm across multiple hosts through one web interface.

**[Live demo](https://demo.citadelplane.com/)** · [Documentation](https://docs.citadelplane.com/) · [Report an issue](https://github.com/Citadel-P/Citadel/issues)

> **Demo login** (read-only) · Username `demo` · Password `citadel-demo`

![Example Citadel dashboard filtered to Production and Storefront, showing fleet totals, CPU and memory trends, deployment health, and recent activity](docs/public/screenshots/dashboard.png)

## What Citadel does

- **Deploy applications** — build images from Git, publish to registries, deploy containers and Compose stacks, and roll back releases.
- **Manage hosts and Swarm** — connect local Docker, remote Agents, and outbound Edge Agents; manage nodes, services, tasks, configs, and secrets.
- **Inspect workloads** — follow logs, open terminals, and track resource usage.
- **Build custom dashboards** — arrange widgets for resource health, metrics, alerts, and activity in [private or shared views](docs/content/docs/resources/dashboards.md).
- **Back up and restore** — protect the control plane, Docker volumes, and supported bind mounts with scheduled backups, retention policies, and restore workflows.
- **Automate operations** — run TypeScript actions, schedule work, respond to webhooks, and check configuration drift.
- **Control access** — manage users, teams, roles, and resource permissions, with MFA, OIDC sign-in, and activity history.

Capabilities vary by edition; see the [Community and Team comparison](docs/content/docs/overview/licensing.md#edition-comparison).

<details>
<summary>Explore Storefront in Citadel · 6 more screenshots</summary>

**Stack files** · [Link environment variables and secrets](docs/content/docs/resources/stacks/web-editor.md#attach-project-files) without putting credentials in Compose.

![Storefront API environment file with variable and secret references highlighted beside the linked bindings](docs/public/screenshots/stack-files-dark.png)

**Network map** · [Trace connections](docs/content/docs/resources/docker/networks.md#explore-connections) from the reverse proxy to the web app, API, cache and database.

![Five Storefront containers on three networks, with the API, Redis and PostgreSQL attached to the internal backend network](docs/public/screenshots/network-map.png)

**Platform security** · [Review a runtime finding](docs/content/docs/resources/platforms/security.mdx#check-deployed-workloads) alongside the protection settings and host updates.

![Storefront API security finding, container privilege rules and update status for three Swarm nodes](docs/public/screenshots/platform-security-dark.png)

**Stack releases** · [Review Git releases](docs/content/docs/resources/stacks/git.md#rollback), preview a release and roll back to an earlier version.

![Storefront releases v3 and v2 with commit IDs, configuration previews and rollback controls](docs/public/screenshots/stack-releases.png)

**Containers** · [Check running containers](docs/content/docs/resources/docker/containers.md) for health, resource usage and published ports.

![Storefront containers with health indicators, CPU and memory usage, ports and backup coverage](docs/public/screenshots/platform-containers-dark.png)

**Backup policies** · [Protect a Stack volume](docs/content/docs/resources/backups.md#backup-policies) and choose where to store snapshots and how many to retain.

![Storefront data volume selected for backup to the Operations backups repository with retention set to fourteen snapshots](docs/public/screenshots/backup-policy-source-destination.png)

</details>

## Try Citadel

Follow the [demo walkthrough](docs/content/docs/guides/demo.mdx) to explore example applications, Git stacks, and a completed backup and restore.

## Install Citadel

Follow the [Quick start](docs/content/docs/getting-started/quick-start.mdx)
to use the [installer](deploy/install/install.sh) or set up Docker Compose manually.
For HTTPS or custom settings, see [Advanced installation](docs/content/docs/getting-started/install.mdx).

## Documentation and contributing

Start with the [quick start](docs/content/docs/getting-started/quick-start.mdx)
for first-run setup and connecting a host. Use the [public API reference](https://docs.citadelplane.com/reference/api/)
to integrate Citadel with scripts and developer tools. Choose
[documentation and API schemas matching your installed version](https://docs.citadelplane.com/reference/releases/#documentation-and-api).

For development and contribution guidelines, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License and editions

Citadel is source-available under the [Elastic License 2.0](LICENSE).

Community is free for personal and internal business production use under these
terms. Team adds paid operational capabilities.

See [editions and licensing](docs/content/docs/overview/licensing.md)
and our [Community commitment](docs/content/docs/overview/community-commitment.md).
