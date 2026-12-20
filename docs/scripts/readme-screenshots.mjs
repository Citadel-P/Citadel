// Demonstration data rendered by the real frontend, never a live installation.
import { prepareSecurity } from "./resource-guide-screenshots.mjs";
import { registerFiles } from "./workload-file-screenshots.mjs";
import { MIN_SCREENSHOT_WIDTH, saveScreenshot } from "./screenshot-output.mjs";

export function prepareDashboard({ routes, fixture, id, platform, capturedAt }) {
  const name = "Production overview";
  const tags = [
    ["Production", "#dbeafe"],
    ["Storefront", "#ede9fe"],
  ].map(([name, color], index) => fixture("AuthorizedTagView", {
    id: id(130 + index),
    name,
    normalizedName: name.toLowerCase(),
    color,
  }));
  routes["/tags"] = { ...routes["/tags"], tags };
  const tagNames = tags.map((tag) => tag.normalizedName);
  const requestedTags = (url) => url.searchParams.getAll("tags");
  const matchesTags = (url, names) =>
    requestedTags(url).every((tag) => names.includes(tag.toLowerCase()));
  routes["/tags/_filter"] = (url) =>
    Object.fromEntries(requestedTags(url).map((tag) => [tag, tag.toLowerCase()]));
  // Staging belongs to Storefront as well, but lacks the Production tag.
  const scoped = (url, production, staging) => [
    ...(matchesTags(url, tagNames) ? production : []),
    ...(matchesTags(url, ["storefront"]) ? staging : []),
  ];
  const summary = fixture("DashboardSummaryView", {
    id: id(100),
    name,
    visibility: "InstanceShared",
    revision: 1,
    canEdit: true,
    canDelete: true,
  });
  const metric = (metric, color) => ({
    kind: "Metrics",
    source: { kind: "Platform", id: platform.id },
    metric,
    color,
    presentation: "Gradient",
    legend: false,
  });
  const widgets = [
    ["Fleet summary", 0, 0, 12, 2, { kind: "FleetSummary", measures: ["Platforms", "Workloads", "Alerts"] }],
    ["CPU usage", 0, 2, 6, 5, metric("Cpu", "Blue")],
    ["Memory usage", 6, 2, 6, 5, metric("Memory", "Violet")],
    ["Deployment state", 0, 7, 4, 5, { kind: "ResourceState", resourceKind: "Deployment" }],
    ["Needs attention", 4, 7, 4, 5, { kind: "NeedsAttention", kinds: [], tab: "All", limit: 3 }],
    ["Recent activity", 8, 7, 4, 5, { kind: "RecentActivity", limit: 4 }],
  ].map(([title, x, y, w, h, settings], index) => ({
    id: id(101 + index),
    title,
    layout: { x, y, w, h },
    settings,
  }));
  routes["/profile/dashboard-default"] = { dashboardId: summary.id };
  routes[`/dashboards/${summary.id}`] = {
    summary,
    configuration: {
      schemaVersion: 2,
      description: "Storefront, background workers, and their Docker hosts.",
      rangeMinutes: 360,
      tags: tags.map((tag) => tag.name),
      widgets,
    },
  };
  routes["/dashboards/sources"] = (url) => [
    fixture("DashboardSourceView", {
      id: platform.id,
      name: platform.name,
      platformId: platform.id,
      status: "Online",
      matchesTags: matchesTags(url, tagNames),
    }),
  ];

  const statsPath = `/platforms/${platform.id}/stats`;
  const defaultStats = routes[statsPath];
  const samples = Array.from({ length: 361 }, (_, minute) => {
    const pulse = (center, width) => Math.exp(-(((minute - center) / width) ** 2));
    return fixture("PlatformStatView", {
      created: capturedAt / 1000 - (360 - minute) * 60,
      cpuUsage:
        9 + minute * 0.022 + 1.6 * Math.sin(minute / 8) + Math.sin(minute / 3) +
        10 * pulse(44, 9) + 24 * pulse(124, 11) + 15 * pulse(230, 16) + 22 * pulse(296, 12),
      memoryUsage:
        42 + minute * 0.026 + 0.55 * Math.sin(minute / 11) +
        (minute >= 71 ? 5 : 0) + (minute >= 158 ? 6 : 0) - (minute >= 277 ? 7 : 0),
    });
  });
  routes[statsPath] = (url) =>
    url.searchParams.get("minutes") === "360" ? { stats: samples } : defaultStats;

  const states = [
    ["Platform", "Online", 2],
    ["Deployment", "Healthy", 19],
    ["Deployment", "Stopped", 2],
    ["Deployment", "Degraded", 1],
    ["Stack", "Healthy", 4],
    ["SwarmService", "Healthy", 6],
  ].map(([kind, state, count]) => ({ kind, state, count }));
  const rows = [
    ["Deployment", "checkout-api", "Degraded", "Degraded"],
    ["Stack", "Storefront", "Healthy", "Policy findings"],
    ["SwarmService", "background-worker", "Healthy", "Image update"],
  ].map(([kind, name, state, code], index) => ({
    id: id(110 + index),
    kind,
    name,
    state,
    reasons: [code === "Policy findings"
      ? { code, occurrences: 1, findings: ["Service api: No-new-privileges is off."] }
      : { code, occurrences: 1 }],
  }));
  const stagingRow = {
    id: id(113),
    kind: "Deployment",
    name: "checkout-staging",
    state: "Failed",
    reasons: [{ code: "Failed", occurrences: 1 }],
  };
  routes["/dashboards/fleet"] = (url) => {
    const { searchParams } = url;
    const read = searchParams.get("read");
    const tab = searchParams.get("tab");
    const kinds = searchParams.get("kinds");
    const scopeStates = scoped(url, states, [{ kind: "Deployment", state: "Failed", count: 1 }]);
    const scopeRows = scoped(url, rows, [stagingRow]);
    const problems = scopeRows.filter(({ state }) => state !== "Healthy");
    const security = scopeRows.filter(({ reasons }) => reasons[0].findings);
    const updates = scopeRows.filter(({ reasons }) => reasons[0].code === "Image update");
    const results = ({ Problems: problems, Security: security, Updates: updates }[tab] ?? scopeRows)
      .filter((row) => !kinds || kinds.split(",").includes(row.kind));
    const offset = Number(searchParams.get("offset") ?? 0);
    const limit = Number(searchParams.get("limit") ?? 25);
    return {
      alerts: (matchesTags(url, tagNames) ? 2 : 0) + (matchesTags(url, ["storefront"]) ? 1 : 0),
      problems: problems.length,
      security: security.length,
      securityState: "Checked",
      canConfigureSecurity: false,
      updates: updates.length,
      total: scopeRows.length,
      rows: read === "Attention" ? results.slice(offset, offset + limit) : [],
      states: read === "Summary" ? scopeStates : scopeStates.filter((row) => row.kind === kinds),
    };
  };
  const recent = [
    ["Deployment", "orders-api", "DeploymentUpdated", 7],
    ["BackupPolicy", "storefront volumes", "BackupRunCompleted", 18],
    ["Stack", "Storefront", "StackApplied", 32],
    ["SwarmService", "background-worker", "SwarmServiceUpdated", 46],
  ].map(([resourceType, resourceName, eventType, ageMinutes], index) => ({
    id: id(120 + index),
    resourceType,
    resourceName,
    eventType,
    status: "Success",
    createdAt: new Date(capturedAt - ageMinutes * 60_000).toISOString(),
  }));
  const stagingActivity = {
    id: id(124),
    resourceType: "Deployment",
    resourceName: stagingRow.name,
    eventType: "DeploymentApplied",
    status: "Failure",
    createdAt: new Date(capturedAt - 4 * 60_000).toISOString(),
  };
  routes["/activities/recent"] = (url) =>
    scoped(url, recent, [stagingActivity])
      .sort((left, right) => right.createdAt.localeCompare(left.createdAt))
      .slice(0, Number(url.searchParams.get("limit") ?? 5));

  return name;
}

// One hour of Storefront requests with a few busier intervals and a background export.
function statsHistory(fixture, capturedAt, containerId) {
  const counters = {};
  return Array.from({ length: 361 }, (_, i) => {
    const pulse = (center, width) => Math.exp(-(((i - center) / width) ** 2));
    const traffic = 0.6 + 0.22 * Math.sin(i / 12) + 0.13 * Math.cos(i / 4) +
      pulse(52, 12) + 1.8 * pulse(138, 22) + 0.7 * pulse(211, 7) + 1.3 * pulse(286, 28);
    const load = traffic * (1 + 0.19 * Math.sin(i * 2.3) + 0.12 * Math.cos(i * 0.7));
    const batch = pulse(87, 6) + 1.6 * pulse(235, 13) + 0.8 * pulse(326, 7);
    const io = {};
    for (const [field, rate] of Object.entries({
      rxBytes: 59000 * load + 18000 * batch,
      txBytes: 121000 * traffic + 21000 * (1 + Math.cos(i * 1.4)),
      blockReadBytes: 31000 * load + 210000 * batch,
      blockWriteBytes: 63000 * load + 93000 * (i % 40 < 5 ? 1 : 0) + 119000 * batch,
    })) {
      const speed = Math.round(rate * (containerId ? 1 : 3.5));
      io[field + "PerSecond"] = speed;
      io[field + "Delta"] = speed * 10;
      io[field] = counters[field] = (counters[field] ?? 0) + speed * 10;
    }
    const created = capturedAt / 1000 - (360 - i) * 10;
    const memory = 284 + i * 0.22 + 16 * traffic + 28 * batch - (i > 173 ? 42 : 0);
    if (containerId) return fixture("ContainerStatView", {
      created, containerId, ...io,
      cpuUsage: 6 + 19 * load + 17 * batch,
      memoryActive: Math.round(memory * 1024 ** 2),
      memoryLimit: 1024 ** 3,
    });
    const diskTotalBytes = 512 * 1024 ** 3;
    const diskUsedBytes = Math.round((160 + i / 360) * 1024 ** 3);
    return fixture("PlatformStatView", {
      created, ...io,
      cpuUsage: 5 + 9 * load + 7 * batch,
      memoryUsage: 15 + memory / 48,
      diskTotalBytes, diskUsedBytes, diskUsage: 100 * diskUsedBytes / diskTotalBytes,
    });
  });
}

export function prepareReadme({ routes, lookups, fixture, id, caps, version, capturedAt }) {
  routes["/application/info"].version = version;
  routes["/application/info"].realtimeTransport = "WebSocketV1";
  routes["/license/entitlements"].effectiveEdition = "Team";
  routes["/license/entitlements"].status = "Valid";
  routes["/application/info"].informationalVersion = version;
  const preferences = (routes["/profile/preferences"] = {
    theme: "Light",
    themeColor: "Blue",
  });
  const counts = (healthy) =>
    fixture("WorkloadStatusCounts", { total: healthy, healthy });
  const platforms = [false, true].map((swarm, index) =>
    fixture("PlatformView", {
      id: id(index + 1),
      name: swarm ? "Production Swarm" : "Production Docker",
      type: swarm ? "DockerSwarm" : "Docker",
      status: "Online",
      connectorType: swarm ? "Agent" : "Local",
      agentVersion: swarm ? version : null,
      address: swarm
        ? "https://manager.example.com:7443"
        : "unix:///var/run/docker.sock",
      clusterId: swarm ? "production-cluster" : null,
      serverVersion: "28.5.1",
      cpuCount: swarm ? 16 : 8,
      memTotal: 16 * 1024 ** 3,
      imageCount: 8,
      networkCount: 4,
      volumeCount: 5,
      deploymentCount: swarm ? 0 : 3,
      stackCount: 2,
      deploymentStatusCounts: counts(swarm ? 0 : 3),
      stackStatusCounts: counts(2),
      swarmServiceStatusCounts: counts(swarm ? 3 : 0),
      capabilities: { ...caps, canViewLogs: true, canViewStats: true },
      platformDescriptor: {
        $type: swarm ? "DockerSwarm" : "Docker",
        daemonId: `demo-${index}`,
        operatingSystem: "Ubuntu 24.04 LTS",
        architecture: "x86_64",
        containerCount: swarm ? 6 : 5,
        containersRunning: swarm ? 6 : 5,
        containersStopped: 0,
        containersPaused: 0,
        ...(swarm
          ? {
              nodes: 3,
              managers: 3,
              serviceCount: 3,
              runningTaskCount: 6,
              controlAvailable: true,
              localNodeState: "active",
              remoteManagers: [],
            }
          : {}),
      },
      stats: [
        fixture("PlatformStatView", {
          cpuUsage: swarm ? 8.4 : 4.2,
          memoryUsage: swarm ? 23.7 : 18.2,
          diskUsage: 31.4,
          diskTotalBytes: 512 * 1024 ** 3,
          diskUsedBytes: 161 * 1024 ** 3,
          created: capturedAt / 1000,
        }),
      ],
    }),
  );
  routes["/platforms"] = { platforms, capabilities: caps };
  for (const p of platforms) {
    routes[`/platforms/${p.id}`] = p;
    const stats = statsHistory(fixture, capturedAt);
    routes[`/platforms/${p.id}/stats`] = { stats };
  }
  lookups.Platform = platforms;
  routes[`/platforms/${id(2)}/swarm`] = fixture("SwarmOverviewView", {
    platformId: id(2),
    health: "Healthy",
    nodeCount: 3,
    managerCount: 3,
    serviceCount: 3,
    imageCount: 8,
    networkCount: 4,
    volumeCount: 5,
    serviceStatusCounts: counts(3),
    runningTaskCount: 6,
    desiredTaskCount: 6,
    capabilities: caps,
    quorum: {
      state: "Healthy",
      hasLeader: true,
      reachableManagers: 3,
      requiredManagers: 2,
    },
  });
  const backup = (status, platformId = id(1)) =>
    fixture("ResourceBackupSummaryView", {
      status,
      platformId,
      canConfigure: true,
      canConfigureBindMount: true,
      hasResourcePolicy: status === "Protected",
    });
  const storefront = [
    { service: "web", image: "ghcr.io/example/storefront", tag: "1.4.2", networks: ["frontend", "application"] },
    { service: "proxy", image: "caddy", tag: "2-alpine", networks: ["frontend"] },
    { service: "api", image: "ghcr.io/example/api", tag: "1.4.2", networks: ["application", "backend"] },
    { service: "cache", image: "redis", tag: "7-alpine", networks: ["backend"] },
    { service: "postgres", image: "postgres", tag: "17-alpine", networks: ["backend"] },
  ];
  const containers = storefront.map(({ service, image, tag }, i) =>
    fixture("ContainerView", {
      id: id(30 + i),
      containerId: `${["a78c9e41bf05", "8a917bcc73d2", "734cf90a2e1b", "451bf809ead3", "ea938abd210f"][i]}e89011223`,
      name: `storefront-${service}`,
      stackId: id(2),
      hasCitadelOwnershipLabels: true,
      state: "Running",
      health: fixture("ContainerHealthView", {
        status: "Healthy",
        observedAt: capturedAt,
        lastCheckAt: new Date(capturedAt).toISOString(),
        failingStreak: 0,
        reason: "The configured health check is passing.",
      }),
      platformId: id(1),
      controlState: "Idle",
      created: 1791705600000,
      updated: capturedAt,
      capabilities: caps,
      imageView: fixture("ImageView", { name: image, tags: [tag], id: id(50 + i) }),
      ports: service === "proxy" ? { "80/tcp": [{ hostIp: "0.0.0.0", hostPort: "8080" }] } : {},
      backupCoverage: backup(["web", "postgres"].includes(service) ? "Protected" : "NotApplicable"),
      lastStats: fixture("ContainerStatView", {
        containerId: id(30 + i),
        cpuUsage: [0.8, 0.2, 1.6, 0.9, 0.4][i],
        memoryActive: [64, 18, 128, 42, 256][i] * 1024 ** 2,
        memoryLimit: 16 * 1024 ** 3,
      }),
    }),
  );
  routes[`/platforms/${id(1)}/containers`] = { containers, capabilities: caps };
  const api = containers.find((container) => container.name === "storefront-api");
  const history = statsHistory(fixture, capturedAt, api.id);
  routes[`/containers/${api.id}`] = {
    ...api, lastStats: history.at(-1),
    capabilities: { ...caps, canViewStats: true, canViewLogs: true, canOpenTerminal: true, canInspect: true },
  };
  routes[`/containers/${api.containerId}/info`] = fixture("ContainerSummaryView", {
    ...api,
    platformName: platforms[0].name,
    networks: { storefront_application: "172.21.0.3", storefront_backend: "172.22.0.2" },
  });
  routes[`/containers/${api.containerId}/stats`] = { stats: history };
  const statsPath = `/platforms/${api.platformId}/containers/${api.id}#stats`;
  routes["/registries"] = {
    registries: [
      fixture("RegistryView", {
        id: id(4),
        name: "Docker Hub",
        registryHost: "docker.io",
        capabilities: caps,
      }),
    ],
    capabilities: caps,
  };
  routes["/buildProjects"] = { buildProjects: [], capabilities: caps };
  lookups.Registry = routes["/registries"].registries;
  const services = [
    "storefront-web",
    "storefront-cache",
    "background-worker",
  ].map((name, i) =>
    fixture("ManagedSwarmServiceView", {
      id: id(60 + i),
      name,
      dockerName: name,
      dockerServiceId: `service-${i}`,
      health: "Healthy",
      probeHealth: fixture("WorkloadHealth", {
        status: "Healthy", coverageComplete: true,
        counts: fixture("HealthCounts", { healthy: [3, 1, 2][i] }),
        observed: [3, 1, 2][i], expected: [3, 1, 2][i], missing: 0,
        observedAt: capturedAt, evaluatedAt: capturedAt,
        reason: "All configured checks are passing.",
      }),
      platformId: id(2),
      platformName: platforms[1].name,
      platformStatus: "Online",
      controlState: "Idle",
      synchronizationState: "InSync",
      runningTaskCount: [3, 1, 2][i],
      desiredTaskCount: [3, 1, 2][i],
      capabilities: {
        ...caps,
        canApply: true,
        canViewLogs: true,
        canViewStats: true,
      },
      backupCoverage: backup(i === 1 ? "Protected" : "NotApplicable", id(2)),
      spec: fixture("SwarmServiceSpec", {
        image: {
          $type: "External",
          registryId: id(4),
          imageTag: ["nginx:alpine", "redis:alpine", "example/worker:latest"][
            i
          ],
        },
        schedulingMode: "Replicated",
        replicas: [3, 1, 2][i],
        updateBehavior: "Notify",
      }),
    }),
  );
  routes["/swarmServices"] = { swarmServices: services, capabilities: caps };
  for (const service of services) {
    routes[`/swarmServices/${service.id}`] = service;
    routes[`/platforms/${service.platformId}/security/workloads/SwarmService/${service.id}`] = {
      policy: { mode: "Disabled", protections: [], restrictLimits: false },
    };
  }
  for (const type of ["networks", "secrets", "configs"])
    routes[`/platforms/${id(2)}/swarm/${type}`] = {
      items: [],
      capabilities: caps,
    };
  const stack = routes[`/stacks/${id(2)}`];
  Object.assign(stack, {
    name: "Storefront",
    description: "Storefront web app, API, Redis and PostgreSQL behind a Caddy reverse proxy.",
    status: "Healthy",
    probeHealth: fixture("WorkloadHealth", {
      status: "Healthy", coverageComplete: true,
      counts: fixture("HealthCounts", { healthy: containers.length }),
      observed: containers.length, expected: containers.length, missing: 0,
      observedAt: capturedAt, evaluatedAt: capturedAt,
      reason: "All configured checks are passing.",
      members: containers.map((container, i) => fixture("HealthMember", {
        status: "Healthy", available: true,
        containerId: container.id, dockerContainerId: container.containerId,
        platformId: container.platformId, name: container.name,
        service: storefront[i].service,
        state: container.state,
        observation: fixture("ContainerHealthObservation", {
          configuration: "Enabled", result: "Healthy",
          observedAt: capturedAt, lastCheckAt: new Date(capturedAt).toISOString(),
          failingStreak: 0,
        }),
      })),
    }),
    controlState: "Idle",
    platformId: id(1),
    platformName: platforms[0].name,
    platformStatus: "Online",
    platformType: "Docker",
    stackSource: "WebEditor",
    capabilities: {
      ...caps,
      canApply: true,
      canViewLogs: true,
      canViewStats: true,
      canViewReleases: true,
      canViewResourceBindings: true,
      canWriteFiles: true,
      canRevealPrivateEnvFiles: true,
    },
    backupCoverage: backup("Protected"),
    spec: {
      $type: "WebEditor",
      fileSetId: stack.id,
      composeFile: [
        "services:",
        ...storefront.flatMap(({ service, image, tag, networks }) => [
          `  ${service}:`,
          `    image: ${image}:${tag}`,
          `    networks: [${networks.join(", ")}]`,
          ...(service === "proxy" ? [
            '    ports: ["8080:80"]',
            '    volumes: ["./Caddyfile:/etc/caddy/Caddyfile:ro"]',
          ] : []),
          ...(service === "api" ? ["    env_file: [./env/api.env]"] : []),
          ...(service === "postgres" ? ["    env_file: [./env/db.env]"] : []),
        ]),
        "networks:", "  frontend:", "  application:", "  backend:", "    internal: true",
      ].join("\n"),
      updateBehavior: "Notify",
      environmentVariables: [],
      registryId: null,
    },
  });
  routes[`/stacks/${stack.id}/data`] = {
    containers: containers.map((container) =>
      fixture("ContainerRuntimeView", {
        ...container,
        id: container.containerId,
        image: container.imageView.name + ":" + container.imageView.tags[0],
        imageId: container.imageView.id,
        stack: stack.name,
        stackId: stack.id,
        hasCitadelOwnershipLabels: true,
        containerStat: container.lastStats,
      }),
    ),
  };
  const dashboard = prepareDashboard({ routes, fixture, id, platform: platforms[0], capturedAt });
  const observed = new Date(capturedAt - 180_000).toISOString();
  const docker = platforms[0];
  docker.description = "Hosts the Storefront app, API, Redis and PostgreSQL.";
  docker.tags = routes["/tags"].tags;
  docker.platformDescriptor.hostUpdates = { queriedAt: observed, refreshedAt: observed, total: 0 };
  const swarm = platforms[1];
  swarm.platformDescriptor.securityObservedAt = observed;
  swarm.platformDescriptor.security = {
    kernelVersion: "6.8.0-60-generic", cgroupVersion: "2", cgroupDriver: "systemd",
    cpuCfsQuota: true, memoryLimit: true,
    securityOptions: ["name=apparmor", "name=seccomp,profile=builtin"], authorizationPlugins: [],
  };
  routes[`/platforms/${swarm.id}/node-agent-coverage`] = fixture("SwarmNodeAgentCoverage", {
    state: "Complete", isInstalled: true, totalNodes: 3, eligibleNodes: 3, coveredNodes: 3, connectedNodes: 3,
    nodes: ["manager-01", "manager-02", "manager-03"].map((hostname, i) => fixture("NodeAgentCoverage", {
      hostname, dockerNodeId: `demo-node-${i}`, role: "Manager", eligible: true, compatible: true,
      dockerReachable: true, agentConnectionState: "Connected",
      hostUpdates: { queriedAt: observed, refreshedAt: observed, total: i === 1 ? 2 : 0 },
    })),
  });
  prepareSecurity({ routes, platform: swarm, id, capturedAt });
  const host = { name: "DB_HOST", scope: "Global", kind: "Variable", bindingId: id(93) };
  const password = { name: "POSTGRES_PASSWORD", scope: "Stack", kind: "Secret", bindingId: id(94), secretRef: id(96) };
  const cache = { name: "REDIS_URL", scope: "Stack", kind: "Variable", bindingId: id(95) };
  lookups.ResourceBinding = [host, password, cache].map(binding => ({ id: binding.bindingId, name: binding.name, binding }));
  registerFiles(routes, stack.id, [
    {
      path: "env/api.env", kind: "Environment", revision: id(101), project: false,
      content: [
        "APP_ENV=production", "LOG_LEVEL=info", "PORT=8080", "",
        'DB_HOST=${DB_HOST}', "DB_PORT=5432", "DB_NAME=storefront", 'DB_PASSWORD=${POSTGRES_PASSWORD}',
        "", 'REDIS_URL=${REDIS_URL}',
      ].join("\n"),
      bindings: [host, { ...password, destinations: ["DB_PASSWORD"] }, cache],
    },
    {
      path: "env/db.env", kind: "Environment", revision: id(102), project: false,
      content: 'POSTGRES_DB=storefront\nPOSTGRES_PASSWORD=${POSTGRES_PASSWORD}', bindings: [password],
    },
    {
      path: "Caddyfile", kind: "Config", revision: id(103), project: false,
      content: ":80 {\n  reverse_proxy web:3000\n}",
    },
  ]);
  return { platforms, services, stack, preferences, dashboard, storefront, statsPath };
}

export async function mockScreenshotRealtime(context, snapshots = {}) {
  // Fulfil the current realtime protocol locally; never connect to the live Core.
  await context.routeWebSocket("**/api/v1/realtime", (socket) => {
    const send = (message) =>
      socket.send(JSON.stringify({ protocolVersion: 1, ...message }));
    socket.onMessage((raw) => {
      const message = JSON.parse(String(raw));
      if (message.kind === "subscribe") send({ kind: "subscribed" });
      if (message.kind === "invoke") {
        send({
          kind: "completion",
          invocationId: message.invocationId,
          result: null,
        });
        if (message.target === "JoinGroup" && snapshots[message.arguments?.[0]])
          send({ kind: "event", ...snapshots[message.arguments[0]] });
        if (message.target === "StartStackLogs") {
          const logs = [
            "2026-10-18T11:58:00Z [storefront-postgres] database system is ready to accept connections",
            "2026-10-18T11:58:01Z [storefront-cache] Ready to accept connections tcp",
            "2026-10-18T11:58:02Z [storefront-api] Connected to PostgreSQL and Redis",
            "2026-10-18T11:58:03Z [storefront-web] Listening on port 3000",
            "2026-10-18T11:58:04Z [storefront-proxy] Serving initial configuration",
            "2026-10-18T11:59:08Z [storefront-proxy] GET / HTTP/1.1 200",
            "2026-10-18T11:59:09Z [storefront-api] GET /products HTTP/1.1 200",
            "2026-10-18T11:59:18Z [storefront-web] GET /health HTTP/1.1 200",
          ].join("\n");
          send({
            kind: "event",
            target: "SendStackLogs",
            arguments: [Array.from(Buffer.from(logs))],
          });
        }
      }
    });
  });
}

export async function expectDashboardCapture(page, expect) {
  for (const title of ["CPU usage", "Memory usage"]) {
    await expect(page.getByRole("region", { name: title }).locator(".recharts-area-curve")).toBeVisible();
  }
  await expect(page.getByRole("region", { name: "Deployment state" }).locator(".dashboard-state-ring")).toBeVisible();
  const attention = page.getByRole("region", { name: "Needs attention" });
  const recentActivity = page.getByRole("region", { name: "Recent activity" });
  await expect(attention).toContainText("checkout-api");
  await expect(attention.getByRole("button", { name: "View all 3 resources" })).toHaveClass(/dashboard-widget-footer/);
  await expect(recentActivity).toContainText("orders-api");
  await expect(recentActivity.getByText("checkout-staging", { exact: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Remove Production tag filter" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Remove Storefront tag filter" })).toBeVisible();
  const activity = await recentActivity.boundingBox();
  expect(activity.y + activity.height).toBeLessThanOrEqual(page.viewportSize().height);
}

export async function showStackFiles(page, expect) {
  const editor = page.locator("#manual_stack_source");
  await editor.getByRole("button", { name: "env/api.env", exact: true }).click();
  await expect(editor.getByText("Linked to Citadel")).toBeVisible();
  await expect(editor.locator(".file-secret").first()).toBeVisible();
  const files = page.getByRole("link", { name: "Files", exact: true });
  await files.click();
  await expect(files).toHaveAttribute("aria-current", "location");
  await expect(editor.locator(".file-variable").first()).toBeVisible();
  await expect(editor.getByText("Linked to Citadel")).toBeInViewport();
}

export async function showSecurity(page, expect) {
  await page.getByRole("button", { name: /Container privileges/ }).click();
  await page.getByRole("button", { name: "Policy findings for Storefront" }).click();
  await expect(page.getByText(/No-new-privileges is off/)).toBeVisible();
  await expect(page.getByText("3/3 nodes checked", { exact: false })).toBeVisible();
  await showPlatformTabs(page);
}

async function showPlatformTabs(page) {
  // Keep the app header in view while scrolling past the platform details.
  await page.getByRole("tablist").first().evaluate(el =>
    el.scrollIntoView({ block: "start", behavior: "instant", container: "nearest" }),
  );
}

export async function clearSidebarHover(page, expect) {
  // The top-left corner reveals the header's collapse button.
  await page.mouse.move(-1, -1);
  await expect(page.locator('[data-slot="sidebar-header"] button')).toHaveCSS("opacity", "0");
}

export async function showStats(page, expect, platform = false) {
  const panels = page.locator('[data-slot="stats-panels"]');
  await expect(panels.locator(".recharts-area-curve")).toHaveCount(platform ? 7 : 6);
  await expect(panels.locator("dd").filter({ hasText: /B\/s/ })).toHaveCount(4);
  if (!platform) {
    const overview = page.getByRole("button", { name: /Container overview/ });
    if (await overview.getAttribute("aria-expanded") === "true") await overview.click();
  }
  await showPlatformTabs(page);
  await expect(panels.locator(".recharts-surface").last()).toBeInViewport({ ratio: 1 });
}

export async function captureReadme({
  page,
  origin,
  root,
  expect,
  data,
  statsOnly = false,
}) {
  for (const [name, path, ready] of [
    ["dashboard", "/", data.dashboard],
    ["dashboard-dark", "/", data.dashboard],
    ["platforms", "/platforms", "Production Docker"],
    [
      "platform-containers",
      `/platforms/${data.platforms[0].id}/containers`,
      "storefront-web",
    ],
    ["swarm-services", "/swarm-services", "storefront-web"],
    [
      "swarm-service-config",
      `/swarm-services/edit/${data.services[0].id}/`,
      "storefront-web",
    ],
    ["stacks", `/stacks/edit/${data.stack.id}/`, "Storefront"],
    ["platforms-dark", "/platforms", "Production Docker"],
    ["platform-containers-dark", `/platforms/${data.platforms[0].id}/containers`, "storefront-postgres"],
    ["stack-files", `/stacks/edit/${data.stack.id}#config`, "Storefront"],
    ["stack-files-dark", `/stacks/edit/${data.stack.id}#config`, "Storefront"],
    ["platform-security", `/platforms/edit/${data.platforms[1].id}#security`, "Production Swarm"],
    ["platform-security-dark", `/platforms/edit/${data.platforms[1].id}#security`, "Production Swarm"],
    ["container-stats", data.statsPath, "CPU Usage"],
    ["container-stats-dark", data.statsPath, "CPU Usage"],
    ["platform-stats", `/platforms/edit/${data.platforms[0].id}#stats`, "Production Docker"],
    ["platform-stats-dark", `/platforms/edit/${data.platforms[0].id}#stats`, "Production Docker"],
  ]) {
    const stats = name.includes("-stats");
    if (statsOnly && !stats) continue;
    const dashboard = name.startsWith("dashboard");
    const containers = name.startsWith("platform-containers");
    const height = stats
      ? (name.startsWith("platform-stats") ? 1360 : 900)
      : dashboard ? 860 : containers ? 800 : 1000;
    await page.setViewportSize({ width: MIN_SCREENSHOT_WIDTH, height });
    data.preferences.theme = name.endsWith("-dark") ? "Dark" : "Light";
    // Changing only the fragment keeps the previous theme and editor state.
    if (new URL(page.url()).pathname === new URL(path, origin).pathname)
      await page.goto("about:blank");
    await page.goto(origin + path, { waitUntil: "networkidle" });
    await expect(page.getByText(ready, { exact: true }).first()).toBeVisible({ timeout: 15000 });
    if (dashboard) {
      await page.getByRole("button", { name: "Collapse resource header" }).click();
      await expect(page.getByRole("button", { name: "More actions", exact: true })).toBeVisible();
      await expectDashboardCapture(page, expect);
    }
    if (name === "stacks") {
      await page.getByRole("tab", { name: "Services", exact: true }).click();
      await expect(
        page.getByText("Ready to accept connections tcp", { exact: false }),
      ).toBeVisible();
    }
    if (name.startsWith("stack-files")) await showStackFiles(page, expect);
    if (name.startsWith("platform-security")) await showSecurity(page, expect);
    if (stats) await showStats(page, expect, name.startsWith("platform-stats"));
    if (containers) {
      await expect(page.getByLabel("Host details")).toContainText("Up to date");
      await expect(page.getByText("storefront-postgres", { exact: true })).toBeInViewport({ ratio: 1 });
    }
    await clearSidebarHover(page, expect);
    expect(await page.locator("[data-sonner-toast]").count()).toBe(0);
    await expect(
      page.getByText("Live updates unavailable", { exact: false }),
    ).toHaveCount(0);
    await expect(page.locator("html")).toHaveClass(
      name.endsWith("-dark") ? /dark/ : /light/,
    );
    await expect(page.locator("html")).toHaveAttribute("data-theme-color", "blue");
    await page.evaluate(() => document.fonts.ready);
    await expect(page.locator('div[style*="position: fixed"][style*="height: 2px"] > div').first()).toHaveCSS("width", "0px");
    await saveScreenshot(page, {
      path: `${root}/docs/public/screenshots/${name}.png`,
      animations: "disabled",
    });
    if (name === "dashboard") {
      await page.getByRole("button", { name: "Remove Production tag filter" }).click();
      await expect(page.getByRole("region", { name: "Recent activity" })).toContainText("checkout-staging");
    }
    if (dashboard) await page.getByRole("button", { name: "Expand resource header" }).click();
    console.log(`Captured ${name}`);
  }
}
