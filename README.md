<p align="center">
  <img src="docs/public/logo.svg" alt="" width="72" height="72">
</p>

<h1 align="center">Citadel</h1>

<p align="center">
  <strong>Manage your Docker hosts and Swarm clusters from one self-hosted dashboard.</strong>
</p>

<p align="center">
  <a href="https://demo.citadelplane.com/"><strong>Try the live demo</strong></a> ·
  <a href="https://docs.citadelplane.com/getting-started/quick-start/"><strong>Install Citadel</strong></a> ·
  <a href="https://docs.citadelplane.com/">Documentation</a>
</p>

<p align="center">
  Read-only demo · Username <code>demo</code> · Password <code>citadel-demo</code>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/dashboard-dark.png">
  <img src="docs/public/screenshots/dashboard.png" alt="Storefront production dashboard with CPU and memory trends, deployment health, workloads needing attention, and recent activity" width="100%">
</picture>

**Already running Docker?** [Adopt containers or import Compose and Swarm stacks](docs/content/docs/guides/adopting-existing-workloads.md) without restarting them. Connect remote hosts with [Direct or Edge Agents](docs/content/docs/resources/platforms/index.mdx).

**Citadel Community is free** for personal and internal business use, with no license limits on hosts or workloads. [Compare editions](docs/content/docs/overview/licensing.md#edition-comparison)

## Deploy from Git or the web editor

Bring your Compose files and [link variables and secrets](docs/content/docs/resources/stacks/web-editor.md#attach-project-files) to keep credentials out of Git.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/stack-files-dark.png">
  <img src="docs/public/screenshots/stack-files.png" alt="Storefront API environment file with the database host, password, and Redis URL linked to Citadel variables and secrets" width="100%">
</picture>

Preview the files behind each release and [roll back to a previous configuration](docs/content/docs/resources/stacks/git.md#rollback).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/stack-releases-dark.png">
  <img src="docs/public/screenshots/stack-releases.png" alt="Storefront releases v3 and v2 with their Git commits, configuration previews, and rollback controls" width="100%">
</picture>

## Troubleshoot running applications

Compare container health and resource usage, then [follow logs or open a terminal](docs/content/docs/resources/docker/containers.md).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/platform-containers-dark.png">
  <img src="docs/public/screenshots/platform-containers.png" alt="Storefront containers with health indicators, resource usage, published ports, and backup coverage" width="100%">
</picture>

[Open the network map](docs/content/docs/resources/docker/networks.md#explore-connections) to see which containers share your database network.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/network-map-dark.png">
  <img src="docs/public/screenshots/network-map.png" alt="Storefront network map showing five containers across three networks, with the API, Redis, and PostgreSQL on the backend network" width="100%">
</picture>

## Protect your workloads

[Check running services against security policies](docs/content/docs/resources/platforms/security.mdx#check-deployed-workloads) before enforcing new rules.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/platform-security-dark.png">
  <img src="docs/public/screenshots/platform-security.png" alt="Storefront API privilege finding alongside the platform protection settings and update status for three Swarm nodes" width="100%">
</picture>

[Back up Docker volumes](docs/content/docs/resources/backups.md#backup-policies) to local or S3-compatible storage. Restore a separate copy while your app keeps using the original.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/backup-policy-source-destination-dark.png">
  <img src="docs/public/screenshots/backup-policy-source-destination.png" alt="Backup policy for the Storefront data volume with the Operations backups repository selected and retention set to 14 snapshots" width="100%">
</picture>

---

[Quick start](https://docs.citadelplane.com/getting-started/quick-start/) · [Demo walkthrough](docs/content/docs/guides/demo.mdx) · [API reference](https://docs.citadelplane.com/reference/api/) · [Report an issue](https://github.com/Citadel-P/Citadel/issues) · [Contribute](CONTRIBUTING.md)

Citadel is source-available under the [Elastic License 2.0](LICENSE).
