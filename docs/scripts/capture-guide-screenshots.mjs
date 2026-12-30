// Run against the frontend dev server: node docs/scripts/capture-guide-screenshots.mjs readme
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { GUIDE_SCREENSHOT_SCALE, MIN_SCREENSHOT_WIDTH, saveScreenshot } from "./screenshot-output.mjs";
const require = createRequire(
  new URL("../../test/e2e/package.json", import.meta.url),
);
const { chromium, expect } = require("@playwright/test");
import fs from "node:fs/promises";
const root = fileURLToPath(new URL("../../", import.meta.url));
const origin =
  process.env.CITADEL_SCREENSHOT_BASE_URL ?? "http://localhost:5173";
// Fresh browser context; all application API requests use demonstration fixtures.
// Never forward an unknown request or a mutation to a running backend.
const schemas = JSON.parse(await fs.readFile(`${root}/schema/v1.json`, "utf8"))
  .components.schemas;
const id = (n) => `00000000-0000-4000-8000-${String(n).padStart(12, "0")}`;
const capturedAt = Date.parse("2026-10-18T12:00:00Z");
const version = JSON.parse(await fs.readFile(`${root}/version.json`, "utf8")).version;
const caps = { canRead: true, canWrite: true, canExecute: true };
function sample(s) {
  if (s.$ref) return sample(schemas[s.$ref.split("/").at(-1)]);
  if (s.oneOf) return sample(s.oneOf[0]);
  if (s.allOf) return Object.assign({}, ...s.allOf.map(sample));
  if (s.enum) return s.enum[0];
  const t = Array.isArray(s.type)
    ? s.type.includes("null")
      ? "null"
      : s.type[0]
    : s.type;
  if (t === "object")
    return Object.fromEntries(
      Object.entries(s.properties ?? {}).map(([k, v]) => [k, sample(v)]),
    );
  if (t === "array") return [];
  if (t === "boolean") return false;
  if (t === "integer" || t === "number") return 0;
  if (t === "null") return null;
  return s.format === "uuid"
    ? id(99)
    : s.format === "date-time"
      ? "2026-01-01T12:00:00Z"
      : "";
}
const fixture = (name, overrides) => ({
  ...sample(schemas[name]),
  ...overrides,
});
const platform = fixture("PlatformView", {
  id: id(1),
  name: "Production Swarm",
  type: "DockerSwarm",
  status: "Online",
  connectorType: "Agent",
  address: "https://manager.example.com:7443",
  clusterId: "demo-cluster",
  capabilities: caps,
  stats: [],
});
const stack = fixture("StackView", {
  id: id(2),
  name: "Storefront",
  stackSource: "Git",
  platformId: id(1),
  platformName: platform.name,
  platformType: "DockerSwarm",
  platformStatus: "Online",
  capabilities: caps,
  spec: {
    $type: "Git",
    gitRepoId: id(3),
    branch: "main",
    composePaths: [
      "stacks/storefront/compose.yaml",
      "stacks/storefront/compose.production.yaml",
    ],
    composeEnvFilesFromRepo: ["stacks/storefront/production.env"],
    workingDirectory: "stacks/storefront",
    watchPaths: ["stacks/storefront/**", "shared/**"],
    registryId: id(4),
    updateBehavior: "Notify",
    buildImageBindings: [],
  },
  driftPolicy: { mode: "Disabled" },
  tags: [],
});
const repo = fixture("GitRepositoryView", {
  id: id(3),
  name: "Application infrastructure",
  url: "https://git.example.com/team/infrastructure.git",
  branch: "main",
  capabilities: caps,
  status: "Synced",
});
const backupRepo = fixture("BackupRepositoryView", {
  id: id(5),
  name: "Operations backups",
  type: "S3Compatible",
  status: "Ready",
  capabilities: caps,
  spec: {
    $type: "S3Compatible",
    bucket: "example-backups",
    endpoint: "https://s3.example.com",
    prefix: "production",
    region: "us-east-1",
  },
});
const policy = fixture("BackupPolicyView", {
  id: id(6),
  name: "Storefront volumes",
  cron: "0 2 * * *",
  timeZone: "UTC",
  enabled: true,
  backupRepositoryId: id(5),
  runAsActorId: id(8),
  source: { $type: "Stack", stackId: id(2) },
  keepLastSuccessful: 14,
  timeoutSeconds: 1800,
  alertOnFailure: true,
  capabilities: caps,
});
const action = fixture("ScriptView", {
  id: id(7),
  name: "Scheduled inventory check",
  code: 'console.log("Inventory check", args.environment);',
  defaultArgsJson: '{"environment":"production"}',
  enabled: true,
  runAsActorId: id(8),
  timeoutSeconds: 120,
  alertOnFailure: true,
  scheduleEnabled: true,
  scheduleCron: "0 8 * * 1-5",
  scheduleTimeZone: "UTC",
  capabilities: caps,
});
const role = fixture("RoleView", {
  id: id(9),
  name: "Operations reader",
  roleType: "Custom",
  permissions: ["Platform", "Deployment", "Stack"].map((resourceType) => ({
    resourceType,
    permissionLevel: "Read",
    specificPermissions: [],
  })),
});
const coverage = fixture("SwarmNodeAgentCoverage", {
  state: "Partial",
  isInstalled: true,
  canManageNodeAgents: true,
  totalNodes: 3,
  eligibleNodes: 3,
  coveredNodes: 2,
  connectedNodes: 1,
  offlineNodes: 1,
  nodes: [
    ["manager-01", "manager", "ManagerConnector", true],
    ["worker-01", "worker", "Satellite", true],
    ["worker-02", "worker", "Satellite", false],
  ].map(([hostname, role, dataSource, online], i) =>
    fixture("NodeAgentCoverage", {
      dockerNodeId: `demo-node-${i}`,
      hostname,
      role,
      dataSource,
      eligible: true,
      dockerReachable: online,
      projectionStale: false,
      architecture: "amd64",
      agentConnectionState: online ? "Connected" : "Offline",
      reasons: online ? [] : ["AgentOffline"],
    }),
  ),
});
const lookups = {
  Platform: [platform],
  Stack: [stack],
  GitRepository: [repo],
  Registry: [{ id: id(4), name: "Docker Hub" }],
  BackupRepository: [backupRepo],
  RunAsActor: [{ id: id(8), name: "Operations runner" }],
};
const routes = {
  "/setup/status": {
    requiresSetup: false,
    passwordMinimumLength: 15,
    passwordMaximumLength: 128,
  },
  "/profile/preferences": { theme: "Light", themeColor: "Blue" },
  "/profile": {
    id: id(10),
    displayName: "Demo Administrator",
    email: "admin@example.com",
    teams: [],
    directRoles: [],
    authentication: { type: "Local", label: "Local" },
    authorization: {
      isAdministrator: true,
      writableResourceTypes: ["Deployment"],
      alertRules: caps,
      bindings: caps,
      tags: caps,
    },
  },
  "/application/info": {
    name: "Citadel",
    version,
    informationalVersion: version,
    realtimeTransport: "WebSocketV1",
  },
  "/platforms": { platforms: [platform], capabilities: caps },
  [`/platforms/${id(1)}`]: platform,
  [`/platforms/${id(1)}/node-agent-coverage`]: coverage,
  [`/platforms/${platform.id}/security`]: {
    revision: 1, canManage: true,
    policy: { mode: "Disabled", protections: [], restrictLimits: false },
  },
  [`/platforms/${platform.id}/security/findings`]: {
    affected: 0, items: [], unevaluated: 0,
  },
  [`/platforms/${id(1)}/swarm`]: fixture("SwarmOverviewView", {
    nodeCount: 3,
    managerCount: 1,
    health: "Healthy",
  }),
  "/alertEvents": { pagedResult: { items: [], totalCount: 0 } },
  "/tags": { tags: [], capabilities: caps },
  "/license/entitlements": {
    effectiveEdition: "Team",
    status: "Valid",
    capabilities: [
      "AdvancedAlerting",
      "AutomatedOperations",
      "CustomAccessControl",
    ].map((capability) => ({ capability, enabled: true })),
  },
  [`/stacks/${id(2)}`]: stack,
  [`/stacks/${id(2)}/_cfg`]: stack,
  [`/stacks/${id(2)}/drift`]: fixture("StackDrift", { items: [] }),
  [`/platforms/${platform.id}/security/workloads/Stack/${stack.id}`]: {
    policy: { mode: "Disabled", protections: [], restrictLimits: false },
  },
  [`/gitRepositories/${id(3)}`]: repo,
  [`/gitRepositories/${id(3)}/refs`]: {
    refs: [
      fixture("GitRepositoryRefView", {
        id: id(11),
        gitRepositoryId: id(3),
        branch: "main",
        status: "Synced",
        resolvedCommitSha: "a1b2c3d4e5f6789012345678901234567890abcdef",
      }),
    ],
  },
  "/buildProjects": { projects: [], capabilities: caps },
  "/backupRepositories": { repositories: [backupRepo], capabilities: caps },
  [`/backupPolicies/${id(6)}`]: policy,
  "/backupPolicies/platform-summaries": { platforms: [] },
  [`/stacks/${id(2)}/backup-source-preview`]: {
    stackId: stack.id,
    stackName: "Storefront",
    platformId: id(1),
    platformName: platform.name,
    volumes: [
      {
        name: "storefront_data",
        nodeHostname: "worker-01",
        dockerNodeId: "demo-node-1",
        kind: "Named",
        isExternal: false,
        isShared: false,
        hasBackupCoverage: true,
      },
    ],
    warnings: [],
  },
  [`/scripts/${id(7)}`]: action,
  "/scripts": { scripts: [action], capabilities: caps },
  "/alertRules": { alertRules: [], capabilities: caps },
  "/alertRules/channels": { channels: [], capabilities: caps },
  "/roles": { roles: [role], capabilities: caps },
};
routes["/roles/permissions/matrix"] = JSON.parse(
  await fs.readFile(
    new URL("./fixtures/guide-permissions.json", import.meta.url),
    "utf8",
  ),
);
routes[`/gitRepositories/${id(3)}/compose-projects`] = {
  projects: [
    {
      composePaths: stack.spec.composePaths,
      envFilePaths: stack.spec.composeEnvFilesFromRepo,
      workingDirectory: stack.spec.workingDirectory,
      suggestedWatchPaths: stack.spec.watchPaths,
    },
  ],
};
routes["/platforms/agent/setup"] = {};
const recoveryPlatform = fixture("PlatformView", {
  id: id(20),
  name: "Production Docker",
  type: "Docker",
  status: "Online",
  connectorType: "Agent",
  address: "https://docker.example.com:7443",
  capabilities: caps,
  stats: [],
});
const recoveryPolicy = {
  ...policy,
  id: id(21),
  name: "Application volumes",
  source: { $type: "Stack", stackId: id(22) },
  capabilities: { ...policy.capabilities, canRestore: true },
};
const backupRun = fixture("BackupRunView", {
  id: id(23),
  backupPolicyId: recoveryPolicy.id,
  backupRepositoryId: backupRepo.id,
  policyNameSnapshot: recoveryPolicy.name,
  sourceSnapshot: recoveryPolicy.source,
  repositoryTypeSnapshot: "S3Compatible",
  status: "Succeeded",
  snapshotAvailability: "Available",
  trigger: "Manual",
  startedAt: "2026-01-01T08:00:00Z",
  completedAt: "2026-01-01T08:01:00Z",
  items: ["application_data", "application_uploads"].map((volumeName, i) =>
    fixture("BackupRunItemView", {
      id: id(24 + i),
      backupRunId: id(23),
      platformId: recoveryPlatform.id,
      volumeName,
      status: "Succeeded",
      resticSnapshotId: i === 0 ? "a1b2c3d4" : "e5f60718",
    }),
  ),
});
const demoUser = fixture("UserView", {
  id: id(26),
  name: "Application operator",
  email: "operator@example.com",
  isEnabled: true,
  capabilities: caps,
  roles: [{ id: role.id, name: role.name }],
  teams: [],
  resourceAccesses: [
    {
      resourceType: "Stack",
      resourceId: stack.id,
      resourceName: stack.name,
      permissionLevel: "Write",
      specificPermissions: [],
    },
  ],
});
const failedActivity = fixture("ActivityView", {
  id: id(27),
  eventType: "DeploymentApplied",
  resourceType: "Deployment",
  resourceId: id(28),
  resourceName: "Storefront web",
  platformId: recoveryPlatform.id,
  platformName: recoveryPlatform.name,
  platformStatus: "Online",
  status: "Failure",
  actorId: id(10),
  actorName: "Demo Administrator",
  actorType: "User",
  info: {
    $type: "DeploymentApplied",
    deployment: {
      id: id(28),
      name: "Storefront web",
      platformId: recoveryPlatform.id,
      spec: {
        image: {
          $type: "External",
          imageTag: "nginx:demo-missing",
          registryId: id(4),
        },
        networks: ["bridge"],
        ports: ["8080:80"],
      },
    },
    result: {
      message:
        "Failed to pull nginx:demo-missing: manifest unknown: manifest unknown",
      containerIds: [],
    },
  },
});
routes[`/platforms/${recoveryPlatform.id}`] = recoveryPlatform;
routes["/platforms"].platforms.push(recoveryPlatform);
lookups.Platform.push(recoveryPlatform);
routes[`/backupPolicies/${recoveryPolicy.id}`] = recoveryPolicy;
routes["/backupRuns"] = { runs: [backupRun] };
routes["/backupRestoreRuns"] = { runs: [] };
routes[`/users/${demoUser.id}`] = demoUser;
routes["/teams"] = { teams: [], pagedResult: { items: [], totalCount: 0 } };
routes["/users"] = { pagedResult: { items: [], totalCount: 0 } };
routes["/stacks"] = {
  stacks: [stack, { ...stack, id: id(29), name: "Internal tools" }],
  capabilities: caps,
};
routes["/activities"] = {
  pagedResult: {
    items: [failedActivity],
    totalCount: 1,
    page: 1,
    pageSize: 20,
  },
};
routes[`/activities/${failedActivity.id}`] = failedActivity;
const statsOnly = process.argv.includes("stats");
const readmeMode = process.argv.includes("readme") || statsOnly;
const mobileMode = process.argv.includes("mobile");
const portalMode = process.argv.includes("portal");
const { prepareReadme, captureReadme, mockScreenshotRealtime } = await import("./readme-screenshots.mjs");
const readmeData = readmeMode || portalMode || mobileMode
  ? prepareReadme({
      routes, lookups, fixture, id, caps,
      version, capturedAt,
    })
  : undefined;
const snapshots = {};
const featureModes = ["network", "health", "volume"].filter(name =>
  process.argv.length === 2 || process.argv.includes(name) || (readmeMode && !statsOnly && name === "network"));
const browser = await chromium.launch();
const context = await browser.newContext({
  viewport: { width: MIN_SCREENSHOT_WIDTH, height: 2000 },
  isMobile: mobileMode,
  hasTouch: mobileMode,
  // Keep even 390px mobile screens and narrow guide dialogs at least 1660px wide.
  deviceScaleFactor: mobileMode ? 5 : portalMode ? 1.2 : readmeMode ? 1 : GUIDE_SCREENSHOT_SCALE,
  colorScheme: "light",
  reducedMotion: "reduce",
  timezoneId: "UTC",
});
await context.addInitScript(() => {
  if (location.protocol === "about:") return;
  // Start each theme with an empty creation form, without the previous capture's draft.
  if (["/deployments/add", "/credentials/add", "/registries/add"].includes(location.pathname)) {
    localStorage.clear();
    sessionStorage.clear();
  }
  localStorage.setItem(
    "theme",
    JSON.stringify({ color: "blue", mode: "light" }),
  );
});
const unknown = new Set(),
  errors = [];
await context.route("**/api/v1/**", async (route) => {
  const req = route.request();
  const url = new URL(req.url());
  const path = url.pathname.replace("/api/v1", "");
  let data = typeof routes[path] === "function" ? routes[path](url) : routes[path];
  if (req.method() !== "GET") {
    unknown.add(`${req.method()} ${path}`);
    return route.abort();
  }
  if (path === "/authentication/refresh")
    data = {
      accessToken: `e30.${Buffer.from(JSON.stringify({ sub: id(10), exp: 2000000000 })).toString("base64url")}.demo`,
    };
  else if (path === "/lookup")
    data = (lookups[url.searchParams.get("TargetResourceType")] ?? []).map(
      ({ id, name, binding }) => ({ id, name, binding }),
    );
  else if (data === undefined) {
    unknown.add(path);
    return route.abort();
  }
  await route.fulfill({
    status: 200,
    contentType: "application/json",
    body: JSON.stringify(data),
  });
});
await mockScreenshotRealtime(context, snapshots);
const page = await context.newPage();
await page.clock.setFixedTime(new Date(capturedAt));
page.on("pageerror", (e) => errors.push(e.message));
page.setDefaultTimeout(15000);
async function capture(name, start, end = start) {
  await start.evaluate((el) =>
    el.scrollIntoView({ block: "start", behavior: "instant" }),
  );
  await page.evaluate(() => document.fonts.ready);
  const first = await start.boundingBox(),
    last = await end.boundingBox();
  const clip = {
    x: first.x,
    y: first.y,
    width: first.width,
    height: last.y + last.height - first.y,
  };
  // FormBuilder places section icons in the gutter outside the section box.
  const formSection = await start.evaluate((el) => el.hasAttribute("data-form-section-current"));
  if (formSection) {
    const gutter = Math.min(32, clip.x);
    clip.x -= gutter;
    clip.width += gutter + 8;
    clip.height += 8;
  }
  if (start === end && !formSection)
    await saveScreenshot(start, {
      path: `${root}/docs/public/screenshots/${name}.png`,
      animations: "disabled",
    });
  else {
    const viewport = page.viewportSize();
    expect(clip.x + clip.width).toBeLessThanOrEqual(viewport.width);
    expect(clip.y + clip.height).toBeLessThanOrEqual(viewport.height);
    await saveScreenshot(page, {
      path: `${root}/docs/public/screenshots/${name}.png`,
      clip,
      animations: "disabled",
    });
  }
}
async function captureThemes(path, render) {
  const preferences = routes["/profile/preferences"];
  const originalTheme = preferences.theme;
  for (const theme of ["Light", "Dark"]) {
    preferences.theme = theme;
    const url = `${origin}/${path}`;
    if (theme === "Dark") await page.goto("about:blank");
    await page.goto(url, { waitUntil: "networkidle" });
    await expect(page.locator("html")).toHaveClass(new RegExp(theme.toLowerCase()));
    await expect(page.locator("html")).toHaveAttribute("data-theme-color", "blue");
    const suffix = theme === "Dark" ? "-dark" : "";
    await render((name, ...args) => capture(name + suffix, ...args));
  }
  preferences.theme = originalTheme;
}

try {
  if (mobileMode) {
    readmeData.stack.driftPolicy = { mode: "DetectOnly" };
    routes[`/stacks/${readmeData.stack.id}/drift`] = fixture("StackDriftReport", {
      stackId: readmeData.stack.id, platformId: readmeData.stack.platformId, drifts: [],
    });
    const { captureMobile } = await import("./portal-screenshots.mjs");
    await captureMobile({ page, origin, root, expect, data: readmeData });
  }
  if (portalMode) {
    const { prepareFeatures } = await import("./feature-screenshots.mjs");
    prepareFeatures({ routes, fixture, id, caps, capturedAt, snapshots, data: readmeData });
    const { capturePortal } = await import("./portal-screenshots.mjs");
    await capturePortal({ page, origin, expect, data: readmeData });
  }
  if (readmeMode)
    await captureReadme({ page, context, origin, root, expect, data: readmeData, statsOnly });
  for (const [name, path] of [
    ["git", `stacks/edit/${id(2)}#config`],
    ["swarm", `platforms/edit/${id(1)}#config`],
    ["backup", `backup-policies/edit/${id(6)}#config`],
    ["scripts", `scripts/edit/${id(7)}#config`],
    ["roles", "access/roles"],
    ["restore", `backup-policies/edit/${recoveryPolicy.id}#runs`],
    ["access", `access/users/edit/${demoUser.id}#config`],
    ["failure", "activities"],
    ["notifications", "alert-rules"],
  ]) {
    if (process.argv.length > 2 && !process.argv.slice(2).includes(name))
      continue;
    await page.setViewportSize({
      width: MIN_SCREENSHOT_WIDTH,
      height: 2000,
    });
    if (!["git", "backup", "restore"].includes(name)) {
      await page.goto(`${origin}/${path}`, { waitUntil: "networkidle" });
      await expect(page.locator("html")).toHaveAttribute("data-theme-color", "blue");
    }
    if (name === "git") await captureThemes(path, async (capture) => {
      await expect(page.locator("#git_stack_source")).toContainText(
        "Application infrastructure",
      );
      await expect(
        page.locator("#git_stack_source .monaco-editor").first(),
      ).toBeVisible();
      await expect(
        page.locator("#git_stack_source .squiggly-error"),
      ).toHaveCount(0);
      await capture("git-stack-source", page.locator("#git_stack_source"));
      await capture("git-stack-watch-paths", page.locator("#git_stack_paths"));
    });
    if (name === "swarm")
      await capture(
        "swarm-node-coverage",
        page.getByRole("region", {
          name: "Cluster node coverage",
          exact: true,
        }),
      );
    if (name === "backup") {
      const license = routes["/license/entitlements"];
      routes["/license/entitlements"] = {
        effectiveEdition: "Community", status: "Community", capabilities: [],
      };
      await captureThemes(path, async (capture) => {
        await expect(page.locator("#source")).toContainText("storefront_data");
        await expect(page.locator("#destination")).toContainText(backupRepo.name);
        await capture("backup-policy-source-destination", page.locator("#source"), page.locator("#destination"));
        const cron = page.locator("#schedule input").first();
        await expect(cron).toBeEnabled();
        await expect(cron).toHaveValue("0 2 * * *");
        await capture("backup-schedule", page.locator("#schedule"));
      });
      const latestRun = {
        ...backupRun, backupPolicyId: policy.id, policyNameSnapshot: policy.name,
        sourceSnapshot: policy.source, trigger: "Schedule", items: [],
        queuedAt: "2026-10-18T02:00:00Z", startedAt: "2026-10-18T02:00:00Z",
        completedAt: "2026-10-18T02:01:14Z",
      };
      await page.goto("about:blank");
      routes[`/backupPolicies/${policy.id}`] = {
        ...policy, firstSuccessfulRunAt: latestRun.completedAt, latestRun,
      };
      await captureThemes(path, async (capture) => {
        const details = page.getByLabel("Backup details");
        await expect(details).toContainText(backupRepo.name);
        await expect(details).toContainText(stack.name);
        await expect(details).toContainText("1m 14s");
        await capture("backup-policy-settings", page.locator("header").filter({ has: details }), page.locator("#backup-settings"));
      });
      routes[`/backupPolicies/${policy.id}`] = policy;
      routes["/license/entitlements"] = license;
    }
    if (name === "scripts") {
      await expect(page.locator("#runtime")).toContainText("Operations runner");
      await capture(
        "scripts-runtime-schedule",
        page.locator("#runtime"),
        page.locator("#schedule"),
      );
    }
    if (name === "roles") {
      await page.getByText("Operations reader", { exact: true }).click();
      const heading = page.getByRole("heading", {
        name: "Operations reader",
        exact: true,
      });
      const detail = heading.locator("xpath=../../..");
      await capture("role-permissions", detail, detail.getByRole("row").nth(4));
    }
    if (name === "restore") await captureThemes(path, async (capture) => {
      await page.getByTitle("Restore backup", { exact: true }).click();
      const dialog = page.getByRole("dialog", { name: "Restore Volume" });
      await dialog.getByLabel("Snapshot Volume").click();
      await page
        .getByRole("option", { name: "application_data", exact: true })
        .click();
      await dialog
        .getByLabel("Target Volume", { exact: true })
        .fill("application_data_recovered");
      await expect(
        dialog.getByRole("button", { name: "Restore", exact: true }),
      ).toBeEnabled();
      await expect(dialog.getByRole("switch")).not.toBeChecked();
      await capture("backup-restore-selection", dialog);
    });
    if (name === "access") {
      await page
        .getByRole("button", { name: "Grant Access", exact: true })
        .click();
      const dialog = page.getByRole("dialog", { name: "Resource Overrides" });
      await dialog.getByRole("combobox").first().click();
      await page.getByRole("option", { name: "Stack", exact: true }).click();
      await expect(
        dialog.getByRole("row").filter({ hasText: "Storefront" }),
      ).toContainText("Write");
      await saveScreenshot(dialog, {
        path: `${root}/docs/public/screenshots/resource-access-grant.png`,
        animations: "disabled",
      });
    }
    if (name === "failure") {
      await page.getByRole("button", { name: /Deployment Applied/ }).click();
      const dialog = page.getByRole("dialog");
      await expect(dialog).toContainText("Failed to pull nginx:demo-missing");
      await expect(dialog.locator(".monaco-editor")).toBeVisible();
      await capture(
        "deployment-failure-details",
        dialog.locator(".p-2").first(),
      );
    }
    if (name === "notifications") {
      for (const [type, label, url] of [
        ["Email", "Operations email", "smtp://demo:password@smtp.example.com:587/?from=alerts@example.com&to=ops@example.com&requirestarttls=yes"],
        ["Discord", "Operations Discord", "discord://example-webhook-token@123456789012345678"],
      ]) {
        await page.getByRole("button", { name: "Add Channel", exact: true }).click();
        const dialog = page.getByRole("dialog", { name: "Add Notification Channel" });
        await dialog.getByPlaceholder("e.g. Engineering Team Channel").fill(label);
        await dialog.getByRole("combobox").click();
        await page.getByRole("option", { name: type, exact: true }).click();
        await dialog.getByLabel("Channel URL").fill(url);
        await dialog.getByLabel("Channel URL").press("Home");
        await dialog.getByRole("heading").click();
        await capture(`notification-channel-${type.toLowerCase()}`, dialog);
        await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
      }
    }
    console.log(`Captured ${name}`);
  }
  if (process.argv.length === 2 || process.argv.includes("security")) {
    const { captureSecurity } = await import("./resource-guide-screenshots.mjs");
    await captureSecurity({ page, routes, platform, id, expect, captureThemes, capturedAt });
  }
  if (process.argv.length === 2 || process.argv.includes("deployment")) {
    const { captureDeployment } = await import("./resource-guide-screenshots.mjs");
    await captureDeployment({ page, lookups, id, expect, captureThemes });
  }
  if (process.argv.length === 2 || process.argv.includes("files")) {
    const { captureWorkloadFiles } = await import("./workload-file-screenshots.mjs");
    await captureWorkloadFiles({ page, expect, captureThemes, routes, lookups, stack, platform: recoveryPlatform, id });
  }
  if (process.argv.length === 2 || process.argv.includes("stack-tutorial")) {
    const { captureStackTutorial } = await import("./workload-file-screenshots.mjs");
    await captureStackTutorial({ page, expect, captureThemes, routes, lookups, stack, platform: recoveryPlatform, id });
  }
  const workflows = ["oidc", "rollback", "updates", "webhooks", "adoption", "hostImport", "dashboard", "backblaze", "upgrade", "infisical", "doppler", "vault", "sops", "registry", "fleet", "build", "teamAccess", "edgeSecurity"];
  for (const name of workflows) {
    if (process.argv.length > 2 && !process.argv.includes(name)) continue;
    const guides = await import("./workflow-screenshots.mjs");
    await guides[name]({
      page, routes, lookups, stack, platform: recoveryPlatform, id, fixture, capturedAt, expect, captureThemes,
    });
    console.log(`Captured ${name}`);
  }
  if (featureModes.length) {
    const { prepareFeatures, captureFeatures } = await import("./feature-screenshots.mjs");
    const data = prepareReadme({ routes, lookups, fixture, id, caps, version, capturedAt });
    const features = prepareFeatures({ routes, fixture, id, caps, capturedAt, snapshots, data });
    await captureFeatures({ page, origin, root, expect, data: features, modes: featureModes, captureThemes });
  }
  expect([...unknown]).toEqual([]);
  expect(errors).toEqual([]);
  console.log(
    "All screenshots captured without browser errors or unmatched API requests.",
  );
} catch (error) {
  console.error({
    unknown: [...unknown],
    errors,
    body: await page.locator("body").innerText(),
  });
  throw error;
} finally {
  await browser.close();
}
