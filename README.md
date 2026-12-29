<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/public/logo-dark.svg">
    <img src="docs/public/logo.svg" alt="" width="72" height="72">
  </picture>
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

<p align="center">
  <a href="docs/public/screenshots/dashboard.png"><img src="docs/public/screenshots/dashboard.png" alt="Compact Storefront dashboard with production filters, CPU and memory trends, deployment health, alerts and recent activity in light mode" width="400"></a>
  <a href="docs/public/screenshots/dashboard-dark.png"><img src="docs/public/screenshots/dashboard-dark.png" alt="Compact Storefront dashboard with production filters, CPU and memory trends, deployment health, alerts and recent activity in dark mode" width="400"></a>
</p>

**Already running Docker?** [Adopt containers and Swarm services or import Compose projects and Swarm stacks](https://docs.citadelplane.com/guides/adopting-existing-workloads/) without restarting them. You can monitor health and [check for updates](https://docs.citadelplane.com/guides/adopting-existing-workloads/#safe-initial-settings) before your first deployment. Automatic deployments and Stack drift repair require a successful first deployment through Citadel.

Connect remote hosts with [Direct or Edge Agents](https://docs.citadelplane.com/resources/platforms/#choose-a-connector).

**Citadel Community is free** for personal and internal business use, with no license limits on hosts or workloads. [Compare editions](https://docs.citadelplane.com/overview/licensing/#edition-comparison) · [Community commitment](https://docs.citadelplane.com/overview/community-commitment/)

## Manage Docker from your phone

Check fleet health, [manage containers](https://docs.citadelplane.com/resources/#table-actions), and follow stack logs in your mobile browser. No app required.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/mobile-dashboard-dark.png">
    <img src="docs/public/screenshots/mobile-dashboard.png" alt="Production dashboard on a phone showing fleet health, CPU and memory usage" width="31%">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/mobile-containers-dark.png">
    <img src="docs/public/screenshots/mobile-containers.png" alt="Five running Docker containers with storefront-web selected and the mobile action bar open" width="31%">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/mobile-stack-dark.png">
    <img src="docs/public/screenshots/mobile-stack.png" alt="Healthy Storefront stack with service images and live logs on a phone" width="31%">
  </picture>
</p>

## Deploy from Git, the web editor, or host files

On a standalone Linux Docker host, [import several Compose projects at once](https://docs.citadelplane.com/resources/stacks/host-files/#import-several-projects) and keep the files where they are. [Link variables and secrets](https://docs.citadelplane.com/guides/variables-and-secrets/) to keep credentials out of Git.

<p align="center">
  <a href="docs/public/screenshots/stack-files.png"><img src="docs/public/screenshots/stack-files.png" alt="Storefront API environment file with the database host, password, and Redis URL linked to Citadel variables and secrets in light mode" width="400"></a>
  <a href="docs/public/screenshots/stack-files-dark.png"><img src="docs/public/screenshots/stack-files-dark.png" alt="Storefront API environment file with the database host, password, and Redis URL linked to Citadel variables and secrets in dark mode" width="400"></a>
</p>

Preview the files behind each release and [roll back to a previous configuration](https://docs.citadelplane.com/resources/stacks/git/#rollback).

<p align="center">
  <a href="docs/public/screenshots/stack-releases.png"><img src="docs/public/screenshots/stack-releases.png" alt="Storefront releases v3 and v2 with their Git commits, configuration previews, and rollback controls in light mode" width="400"></a>
  <a href="docs/public/screenshots/stack-releases-dark.png"><img src="docs/public/screenshots/stack-releases-dark.png" alt="Storefront releases v3 and v2 with their Git commits, configuration previews, and rollback controls in dark mode" width="400"></a>
</p>

## Troubleshoot running applications

Compare container health and resource usage, then [follow logs or open a terminal](https://docs.citadelplane.com/resources/docker/containers/).

<p align="center">
  <a href="docs/public/screenshots/platform-containers.png"><img src="docs/public/screenshots/platform-containers.png" alt="Production Docker host with CPU, memory and disk meters above five Storefront containers, their health and backup coverage in light mode" width="400"></a>
  <a href="docs/public/screenshots/platform-containers-dark.png"><img src="docs/public/screenshots/platform-containers-dark.png" alt="Production Docker host with CPU, memory and disk meters above five Storefront containers, their health and backup coverage in dark mode" width="400"></a>
</p>

[Monitor a container](https://docs.citadelplane.com/operations/platform-monitoring/) in real time or review up to seven days of history. Line up CPU spikes with changes in memory, network traffic, and disk I/O.

<p align="center">
  <a href="docs/public/screenshots/container-stats.png"><img src="docs/public/screenshots/container-stats.png" alt="One hour of CPU, memory, network traffic and disk I/O for the Storefront API container in light mode" width="400"></a>
  <a href="docs/public/screenshots/container-stats-dark.png"><img src="docs/public/screenshots/container-stats-dark.png" alt="One hour of CPU, memory, network traffic and disk I/O for the Storefront API container in dark mode" width="400"></a>
</p>

[Open the network map](https://docs.citadelplane.com/resources/docker/networks/#explore-connections) to see which containers share your database network.

<p align="center">
  <a href="docs/public/screenshots/network-map.png"><img src="docs/public/screenshots/network-map.png" alt="Storefront network map showing five containers across three networks, with the API, Redis, and PostgreSQL on the backend network in light mode" width="400"></a>
  <a href="docs/public/screenshots/network-map-dark.png"><img src="docs/public/screenshots/network-map-dark.png" alt="Storefront network map showing five containers across three networks, with the API, Redis, and PostgreSQL on the backend network in dark mode" width="400"></a>
</p>

## Protect your workloads

Check running services against security policies before enforcing new rules on a [Docker host or Swarm cluster](https://docs.citadelplane.com/resources/platforms/#choose-a-platform-type).

<p align="center">
  <a href="docs/public/screenshots/platform-security.png"><img src="docs/public/screenshots/platform-security.png" alt="Storefront API privilege finding alongside the platform protection settings and update status for three Swarm nodes in light mode" width="400"></a>
  <a href="docs/public/screenshots/platform-security-dark.png"><img src="docs/public/screenshots/platform-security-dark.png" alt="Storefront API privilege finding alongside the platform protection settings and update status for three Swarm nodes in dark mode" width="400"></a>
</p>

[Back up Docker volumes](https://docs.citadelplane.com/resources/backups/#backup-policies) to local or S3-compatible storage, on demand or [on a schedule](https://docs.citadelplane.com/resources/backups/#scheduled-backups). Both options are included in Community. [Try Backblaze B2 and test a restore](https://docs.citadelplane.com/guides/backblaze-b2/) while your app keeps using the original volume.

<p align="center">
  <a href="docs/public/screenshots/backup-policy-source-destination.png"><img src="docs/public/screenshots/backup-policy-source-destination.png" alt="Backup policy for the Storefront Stack with the Operations backups repository selected and retention set to 14 successful runs in light mode" width="400"></a>
  <a href="docs/public/screenshots/backup-policy-source-destination-dark.png"><img src="docs/public/screenshots/backup-policy-source-destination-dark.png" alt="Backup policy for the Storefront Stack with the Operations backups repository selected and retention set to 14 successful runs in dark mode" width="400"></a>
</p>

---

[Quick start](https://docs.citadelplane.com/getting-started/quick-start/) · [Demo walkthrough](https://docs.citadelplane.com/guides/demo/) · [API reference](https://docs.citadelplane.com/reference/api/) · [Report an issue](https://github.com/Citadel-P/Citadel/issues) · [Contribute](CONTRIBUTING.md)

Citadel is source-available under the [Elastic License 2.0](LICENSE).
