---
title: "Roll out updates and maintain a Docker Swarm cluster"
description: "Publish a replicated web service, check a rolling update across its tasks and take a worker out of service for maintenance with Citadel."
---

Your store is about to open a sale. The storefront needs a new landing
page, you expect more traffic than usual and one of the Docker workers
is due for maintenance the following morning. Publishing the page, adding
capacity and moving traffic off a host are three separate decisions.

A replicated Swarm Service lets you make each change independently. In
this example, `storefront-web` serves a static page from three tasks.
Swarm can replace any one of them without moving customer data. Orders
and payments stay outside this Service.

```mermaid
flowchart LR
    accTitle: How customers and operators reach the storefront
    accDescr: Citadel sends the desired Service configuration to a Swarm manager. Swarm schedules three tasks. The routing mesh sends traffic on port 8080 to a task on port 80.
    Core[Citadel] --> Manager[Swarm manager]
    Manager -->|Schedule| Tasks[Three web tasks]
    Client[Store proxy] -->|Port 8080| Mesh[Routing mesh]
    Mesh -->|Port 80| Tasks
```

**Community** includes the manual operations here. The example uses an
administrator account, an existing Linux Swarm, an available manager
and enough spare capacity to run a replacement alongside the current
tasks. For delegated access, review the [Service permissions](/resources/swarm-services#permissions)
and [Platform permissions](/resources/platforms/docker-swarm#permissions).
Publishing a new configuration file also requires Platform Write.

## Seeing the cluster from the manager

Under **Platforms → Add Platform**, choose **Docker Swarm**. Register
the cluster once through an active manager running Docker API 1.41 or
newer. The [connection steps](/resources/platforms/docker-swarm#add-a-swarm-platform)
depend on how the manager reaches Core.

- **Local or Direct Agent** — Select **Test connection**, check the
  detected Cluster ID and manager status, then save the Platform.
- **Edge Agent** — Save the Platform first, enroll the Agent on the
  manager and wait for the Platform to come online.

Check **Nodes** for readiness and verify manager quorum before making
changes. A reachable manager can report a cluster that has lost quorum.

The manager can report which worker runs each task. To see the container's
health, statistics and logs on that worker, open **Config → Cluster node
coverage** and review **Install node agents**. This deploys a Citadel
system Service across eligible nodes. Plan the [node Agent installation](/resources/platforms/docker-swarm#understand-cluster-node-coverage)
before the sale so there is time to check every worker.

![Partial node coverage with a connected manager, one available worker and one offline worker](../../../public/screenshots/swarm-node-coverage.png)

In this snapshot `worker-02` is offline. **Partial** describes where
Citadel can collect observations. It doesn't tell you how many copies of
the storefront are serving requests. Before scheduling maintenance,
restore coverage and confirm that the remaining nodes can carry the load.

## Publishing the storefront

The landing page has its own release cycle, so it runs as an independent
[Swarm Service](/resources/swarm-services). If your storefront already
belongs to a [Swarm Stack](/resources/stacks/swarm), make changes through
that Stack instead.

Under **Swarm Services**, create `storefront-web` on the connected Platform.
Choose **External**, Docker Hub and `nginx:alpine`. Set the scheduling mode
to **Replicated** and **Replicas** to `3`. Docker chooses placement.
Three replicas can share a node. The screenshot shows the scheduling and
image settings on a running Service before adding the published port.

![Storefront web Service configuration showing the external image and three running replicas](../../../public/screenshots/swarm-service-config.png)

Under **Published Ports**, add TCP port `8080` in **Ingress** mode with
target port `80`. Reserve that port across the cluster and restrict
access to the store proxy and trusted test clients. The [Docker routing
mesh](https://docs.docker.com/engine/swarm/ingress/) accepts traffic on
nodes even when they have no local web task. Swarm manages the `ingress`
network automatically.

In **Configuration Files → Add configuration file**, name the file
`index.html` and set its destination to `/usr/share/nginx/html/index.html`.
The revision in the page makes it easy to check what a customer receives.

```html
<!doctype html>
<html lang="en">
  <meta charset="utf-8">
  <title>Storefront</title>
  <h1>Summer sale starts Friday</h1>
  <footer>Storefront revision 1</footer>
</html>
```

Enable **Health Check**. The nginx Alpine image provides `wget`. Under
**Test**, put each argument on its own line so every task checks its
own HTTP server.

```text
CMD
wget
-q
-O
/dev/null
http://127.0.0.1:80/
```

Use an interval of 10 seconds, a timeout of 3 seconds and 3 retries.
Enable **Rolling Update** and save the following settings with the Service.

| Setting | Value | Effect during the sale |
| --- | --- | --- |
| Parallelism | `1` | Replace one task at a time |
| Order | **Start first** | Start a replacement before retiring its predecessor |
| Delay | `10` seconds | Space out successive updates |
| Failure Action | **Pause** | Stop the rollout when Swarm's failure threshold is exceeded |

Select **Apply** to create the Service and publish the file as a versioned
Docker Config. **Rollout in progress** means the manager accepted the
operation. Wait for three running replicas and check **Health** for
current observations on all three.

From a trusted client, replace `worker-01` with a reachable node address
and check the page. Also check the public URL through your usual proxy.

```sh
curl -fsS http://worker-01:8080/ | grep 'Storefront revision'
```

## Opening the sale

Ahead of the traffic peak, check that you have room for five tasks plus
one temporary replacement. Use **Scale** to raise the replica count from
three to five. In **Runtime**, wait for **Replicas** to reach `5/5`,
check the task table for placement and select **Stats** to review CPU
and memory use. Scaling adds replicas of the currently applied configuration.

At launch, update the heading to `Summer sale is open` and the footer
to `Storefront revision 2`. Save and select **Apply**. Neither **Scale**
nor **Restart Tasks** publishes pending file edits. Keep earlier Docker
Configs while older tasks or rollback specifications refer to them.

During the rollout both page revisions may be served. Check **Runtime →
Update**, current tasks and **Activities** for completion, then repeat the
HTTP check through the routing mesh and the store proxy.
One response showing revision 2 proves one request reached the new page.
The task list tells you whether all five replacements finished.

If Swarm pauses, compare the affected task's node and status with a
working task. [Service logs](/resources/swarm-services#view-service-and-task-logs)
come through the manager. A running task's own logs require coverage on
its node. Both views depend on Docker's logging driver and show a recent
snapshot. Correct the saved configuration and apply it again after
reviewing the failure. A paused rollout can leave mixed revisions.

## Taking a worker out for maintenance

Once demand returns to normal, scale back to three replicas and check
the remaining capacity. Review **all** Services on the worker, especially
ones with placement constraints or node-local data. Moving a task leaves
its local volumes behind. [Draining a worker](https://docs.docker.com/engine/swarm/swarm-tutorial/drain-node/)
also leaves standalone containers running there. Make a separate plan
for those containers before shutting down the host.

1. In **Nodes**, select the worker. **Pause** prevents new assignments
   while leaving the existing tasks in place. Choose **Drain** and confirm
   when it is safe to move eligible tasks.
2. Wait for replacements elsewhere. Check the replica count, task health
   and customer URL before taking the worker offline. If tasks stay pending,
   resolve capacity or placement constraints first.
3. After maintenance, check that the worker is ready, restore **Active**
   and verify node coverage again. A drained worker drops out of expected
   coverage until you reactivate it. Once active it can receive new
   assignments. Existing tasks can stay where they are.

At the end of maintenance, customers should still see revision 2, the
Service should have three healthy replicas and the returning worker
should be available for the next rollout.
