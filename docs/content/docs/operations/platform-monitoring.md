---
title: "Platform monitoring"
description: "Monitor platform health, capacity, statistics, and stale data."
---

Citadel reports CPU, memory, network, and Docker storage filesystem usage for
Local, regular Agent, and Platform Edge Agent connections.

See [how to compare host capacity and monitor Docker across locations](/use-cases/multiple-docker-servers).

Open the Platform's **Stats** tab for host history, or a
[container's **Stats** tab](/resources/docker/containers#inspect-a-container)
for an individual workload. If the header reports interrupted live updates,
displayed information may be outdated; follow
[connection troubleshooting](/operations/troubleshooting#live-updates-stop).

![Production Docker platform showing one hour of CPU, memory, network traffic, disk I/O and filesystem usage](../../../public/screenshots/platform-stats.png)
![Production Docker platform showing one hour of CPU, memory, network traffic, disk I/O and filesystem usage](../../../public/screenshots/platform-stats-dark.png)

In this example, disk reads spike around 11:40 while filesystem usage stays
nearly flat. **Disk I/O** measures activity and **Disk Usage** shows how much
space the Docker filesystem uses.

Container CPU shows average usage between successive monitoring readings. A short
burst can appear lower when averaged over the interval. The first reading after
discovery or a restart uses Docker’s shorter sampling window.

## Choose a time range

The **Stats** toolbar sets the same time range for all charts. The default is
**1 hour**. Use **Time range** for presets from **15 minutes** to **7 days**,
or choose **Today** or **Yesterday**.

Hover over a chart to compare readings at the same time, or expand it for a
closer look. When readings start late in the selected range, **Zoom to data**
fits the time axis to the samples and preserves the period totals.
**Pause charts** freezes the display while collection continues.

Chart times use your browser's timezone. Relative ranges and Today follow
incoming live samples. **Yesterday** stays fixed and **Latest** shows the
last reading from that day. CPU **Average** and **Peak** summarize
the plotted samples.
Charts use straight segments and leave gaps where readings are missing. The Y
axis shows percentages or byte units. Metrics are retained for seven days; a new
or disconnected resource may have less history.

History and live charts use averages: 10-second buckets up to one hour, 30-second buckets up
to six hours, one-minute buckets up to one day, five-minute buckets up to three
days, and 15-minute buckets for longer ranges. These averages can smooth brief
spikes; narrow the range for finer detail.

Current usage values are instantaneous; history charts show averages.
If Docker misses a container reading, Platform CPU and memory totals can read low.
The Agent continues reporting available disk usage and resource counts independently.

## Network and disk I/O

The **Network Usage** chart shows receive and send rates in bytes per second
in **Throughput** view. Switch to **Accumulated** to plot bytes received and
sent since the start of the selected period. The two header totals cover the
selected period in both views.

**Disk I/O** offers the same views for block-device reads and writes. Both charts
default to **Throughput**. Each chart's view selection is saved separately in
your browser and shared across Platforms, containers, Deployments, Stacks,
Swarm services and tasks.

Disk I/O measures device reads and writes reported by Docker. Cached file
reads may not generate device reads, and network
filesystems may not appear in these counters.

Rates divide recorded bytes by measured elapsed time in each chart bucket, so
long and short intervals receive the correct weight. The first
sample establishes a baseline, so at least two observations are needed. Counter
resets are handled per container or Swarm Task. Missing readings and an unobserved
reset can leave some traffic unrecorded.

Hosts that do not report block I/O show an unavailable message. Older statistics
remain unavailable for Disk I/O; new samples appear after Core and connected
Agents have been updated. Individual containers, Deployments and Swarm Tasks and
Services share these charts.

### Diagnose a missed container reading

A `Container statistics sample failed` warning identifies `docker_container_id`,
`error_kind`, `retryable`, and the Docker error. Local Core sampling includes the
Platform ID in its log span; Agent sampling reports the details in that Agent's
logs. Successful container readings continue, and sampling tries again on the
next cycle.

A container that stops or disappears between discovery and sampling is logged as
`Container statistics sample skipped` at debug level. To include these lifecycle
races and cycle counts, use `RUST_LOG=info,citadel_docker=debug,citadel_server::workers::platforms=debug`
and restart the process whose logs you are inspecting. Repeated timeout or daemon
errors require investigating the Docker daemon and the identified container;
a missed reading alone does not mean its workload failed.

## History across deployments

A redeploy can replace a container without resetting the Deployment
chart. Here two containers ran in succession under the same Deployment ID.

```mermaid
flowchart LR
    accTitle: One Deployment history across a container replacement
    accDescr: The old and new containers have separate container histories. Their samples contribute to the same Deployment history because the Deployment ID stayed the same.
    Old[Old container] -->|Before redeploy| History[Deployment history]
    New[New container] -->|After redeploy| History
```

Open the Deployment chart to compare usage before and after the release.
For a spike during one container's lifetime, open that container's chart.

Stack charts group history by Compose service within the Stack, and Swarm
service history survives task replacement and scaling. Replacements in the same
known replica slot share a time bucket; separate replicas contribute to the
service total. Unknown replica identities stay separate.

Workload samples are retained for seven days independently of current container
inventory. History remains readable during a replacement when no container is
present. A newly created workload starts its own history even if it reuses a name.
Individual container charts still describe only that container instance.
Missing observations remain gaps.

Compose replica continuity uses the replica number reported by Docker. Samples
without that identity keep their original instance identity. Live Stack totals
wait for readings from every running replica in the time bucket; partial live
readings do not replace a complete saved total.

## Investigate resource pressure

1. Open the affected Platform and check that it is connected and receiving
   current readings. An old chart cannot confirm recovery.
2. Use **Stats** to see whether the increase is sustained and when it started.
   Compare that time with recent deployments, builds, and other operations.
3. For CPU or memory pressure, inspect the busy containers' **Stats** and logs.
   For disk pressure, check the filesystem described below before removing data.
4. After addressing the cause, confirm fresh readings and application health,
   then review the alert's [resolution state](/resources/alert-rules#respond-to-an-alert).

Assign notification channels to the built-in capacity rules under
**Configuration → Alert Rules** to receive future alerts. Custom thresholds and
required-match counts require **Advanced Alerting**.

## Container memory

The Containers table's **Memory** column and memory alerts use Docker's working
set, followed by the memory limit. Container, Stack, Deployment and Swarm Service
memory charts offer two views. **Working set** is the default; the same browser
remembers your choice across these pages.

- **Breakdown** stacks **Non-cache memory**, **Active file cache**, and
  **Inactive file cache**. Non-cache memory includes anonymous allocations, shared
  memory and kernel charges; it is not process RSS or heap size.
- **Working set** shows one series matching Docker's calculation. Changing the
  chart view does not change alert thresholds or table values.

```text
Working set = raw container memory − inactive file cache
Non-cache memory = working set − active file cache
Total charged = non-cache memory + active file cache + inactive file cache
```

Active file cache can remain after a deployment or script finishes. It is
potentially reclaimable filesystem memory, not necessarily an application leak.
The breakdown tooltip also shows working set and total charged memory.

The working set follows [Docker's memory calculation](https://docs.docker.com/reference/cli/docker/container/stats/):
`total_inactive_file` on cgroup v1 and `inactive_file` on cgroup v2. The active
cache measurement uses the corresponding `total_active_file` or `active_file`
counter. Shared memory and tmpfs are not subtracted as filesystem cache.
Missing or inconsistent counters do not produce a fabricated breakdown. Windows
containers can report a working set without a Linux cache breakdown.

Open the Memory value in a container table for a breakdown. Missing or incomplete
cache readings appear as unavailable, including Stack totals when a member lacks
the required reading.

## Disk Usage

Disk Usage is the capacity of the host filesystem containing Docker's
configured data root. It is not the sum of image, container, volume, and build
cache sizes, and it does not represent reclaimable Docker space.

Citadel shows current used and total capacity in the Platform summary and
historical percentage usage in the Platform Stats tab. Missing readings appear
as unavailable rather than zero.

Citadel includes these system rules:

| Rule | Severity | Required matches | Cooldown |
| --- | --- | ---: | ---: |
| Disk above 70% | Warning | 3 | 300 seconds |
| Disk above 90% | Critical | 3 | 300 seconds |

When both thresholds match, the Critical rule takes precedence. Configure
channels on both rules if you need notifications at both severities; cooldown
does not send periodic reminders for an open incident.

Inspect unused [images](/resources/docker/images) and
[volumes](/resources/docker/volumes) before deleting anything. Other files
on the same filesystem can also consume space, so Docker cleanup may not remove
the cause. Confirm that a volume's data is no longer needed before deleting it.

If disk usage is unavailable, verify the host mount below and the Agent version.
A missing reading does not mean the filesystem is empty or that a disk alert
has recovered.

## Backup Summary

The platform summary counts backup policies attached to that platform through a
Docker volume, bind mount, stack, deployment, or managed Swarm Service. Citadel control-plane backups are
instance-wide, so they are shown on the main **Backups** page and are not
included in a platform's total. See
[Backups](/resources/backups#backup-counts) for details.

## Container Mount

Linux Core and Platform Agent containers need this bind mount:

```text
/:/host:ro
```

The mount lets Citadel read filesystem capacity for Docker's configured data
root, including a custom data root on another mounted filesystem. It is
read-only, but it exposes host paths to the trusted Citadel process. Citadel
does not browse or transfer host files through this feature.

Removing the mount disables only disk metrics. CPU, memory, network, and Docker
operations continue. Include the mount when configuring Core and Platform
Agent containers. Build-pool-only Edge Agents do not need it.

Custom packaging can change the in-container mount location with:

```text
CITADEL_HOST_ROOT=/host
```

The environment value and actual bind target must match.

For ZFS, Citadel reports the mounted dataset or filesystem containing Docker's
data root, not whole-pool allocation.
