import { readFile } from "node:fs/promises";
import { project } from "./workload-file-screenshots.mjs";
import { prepareDashboard } from "./readme-screenshots.mjs";

export async function oidc({ page, routes, id, expect, captureThemes }) {
  const providerId = id(151);
  routes[`/oidcProviders/${providerId}`] = {
    id: providerId, name: "company-sso", displayName: "Company SSO", enabled: true,
    issuer: "https://sso.example.com/realms/company", clientId: "citadel",
    hasClientSecret: true, scopes: "openid profile email", requireEmailVerified: true,
    autoProvisionUsers: false, allowEmailAutoLink: false, allowedEmailDomains: "example.com",
    requiredClaimName: "groups", requiredClaimValues: "citadel-users",
  };
  await captureThemes(`oidc-providers/edit/${providerId}#config`, async (capture) => {
    await expect(page.locator("#identity")).toBeVisible();
    await capture("oidc-provider", page.locator("#identity"), page.locator("#client"));
    await capture("oidc-claims", page.locator("#claim-restrictions"));
  });
}

export async function rollback({ page, routes, stack, id, capturedAt, expect, captureThemes }) {
  const spec = stack.spec;
  const releases = ["7935da45bb24e1f8009a6898a9dbb15a3011b0bd", "5aeb347fc9bd99bb09267dc5cbe471cd76c92b93"].map((sha, i) => ({
    id: id(152 + i), status: "Healthy", version: 3 - i, platformId: stack.platformId,
    actorName: "Demo Administrator", actorType: "User", createdAt: new Date(capturedAt - (i + 1) * 86400000).toISOString(),
    spec, source: {
      sourceType: "Git", gitRepositoryName: "Application infrastructure", branch: spec.branch,
      resolvedCommitSha: sha, workingDirectory: spec.workingDirectory, composePaths: spec.composePaths,
      envFilePaths: spec.composeEnvFilesFromRepo, watchPaths: spec.watchPaths,
    },
  }));
  routes[`/stacks/${stack.id}`] = {
    ...stack, status: "Healthy", controlState: "Idle",
    capabilities: { ...stack.capabilities, canViewReleases: true, canApply: true },
  };
  routes[`/stacks/${stack.id}/releases`] = { releases };
  await captureThemes(`stacks/edit/${stack.id}#releases`, async (capture) => {
    const panel = page.getByRole("tabpanel", { name: "Releases" });
    await expect(panel.getByText("v3")).toBeVisible();
    await capture("stack-releases", panel);
    await panel.getByTitle("Preview Config").first().click();
    const sheet = page.getByRole("dialog");
    await expect(sheet.getByText("Release v3 configuration")).toBeVisible();
    const source = sheet.locator("[title='" + releases[0].source.resolvedCommitSha + "']");
    await capture("stack-release-source", sheet.getByText("Release v3 configuration").locator(".."), source.locator("../.."));
  });
}

export async function dashboard({ page, routes, fixture, id, platform, capturedAt, expect, captureThemes }) {
  prepareDashboard({ routes, fixture, id, platform, capturedAt });
  const size = page.viewportSize();
  await page.setViewportSize({ width: size.width, height: 1090 });
  await captureThemes("", async (capture) => {
    await page.getByRole("button", { name: "Edit dashboard" }).click();
    const inspector = page.locator("#widget-settings");
    await expect(inspector).toContainText("Widget library");
    const builder = page.locator(".dashboard-builder-layout");
    await inspector.getByLabel("Find widget").fill("Metric chart");
    await expect(inspector.getByRole("button", { name: "Add Metric chart" })).toBeVisible();
    await capture("dashboard-library", builder);
    await page.locator(".dashboard-builder-canvas").getByRole("button", { name: "CPU usage" }).click();
    await expect(inspector).toContainText("Widget settings");
    await inspector.getByText(/Advanced position/).click();
    await expect(inspector.getByText("Width", { exact: true })).toBeVisible();
    await capture("dashboard-layout", builder);
  });
  await page.setViewportSize(size);
}

export async function updates({ page, routes, stack, platform, id, fixture, capturedAt, expect, captureThemes }) {
  const image = "traefik:3.8";
  const lastCheckedAt = new Date(capturedAt - 60_000).toISOString();
  const comparison = {
    lastCheckedAt,
    currentDigest: "sha256:00c9734983e74ae35a1fc18eaee9e9da13f3dde95c4e45b3b8c3b60e0dbd2d17",
    remoteDigest: "sha256:1b619d8d1a5b81c0669c88bb131d09e8fbf578f5105e6d4bc516121ef7db0a09",
    imageDetails: [{
      os: "linux", architecture: "amd64", currentVersion: "v3.8.0", availableVersion: "v3.8.3", rebuilt: false,
      release: { repository: "traefik/traefik", tag: "v3.8.3", url: "https://github.com/traefik/traefik/releases/tag/v3.8.3" },
    }],
  };
  const deployment = fixture("DeploymentView", {
    id: id(156), name: "Reverse proxy", status: "Healthy", controlState: "Idle", rowVersion: 1,
    platformId: platform.id, platformName: platform.name, platformStatus: "Online",
    capabilities: { ...stack.capabilities, canApply: true },
    imageName: image, spec: {
      image: { $type: "External", registryId: id(4), imageTag: image }, updateBehavior: "Notify", networks: ["bridge"],
    },
    autoUpdateState: { ...comparison, status: "UpdateAvailable" },
  });
  const deploymentPath = `/deployments/${deployment.id}`;
  routes[deploymentPath] = routes[deploymentPath + "/_cfg"] = deployment;
  routes[`/platforms/${platform.id}/security/workloads/Deployment/${deployment.id}`] = {
    policy: { mode: "Disabled", protections: [], restrictLimits: false },
  };
  const size = page.viewportSize();
  await page.setViewportSize({ ...size, width: 1140 });
  await captureThemes(`deployments/edit/${deployment.id}#config`, async (capture) => {
    const notice = page.getByText("Update available:", { exact: true }).locator("../../..");
    await expect(notice.getByRole("link", { name: "View release" })).toBeVisible();
    await capture("deployment-image-update", notice);
    await notice.getByRole("button", { name: "Image details" }).click();
    const details = page.getByRole("dialog", { name: "Image details" });
    await expect(details.getByText("v3.8.3", { exact: true })).toBeVisible();
    await capture("image-update-details", details);
  });
  await page.setViewportSize(size);

  const webDigest = "sha256:25a0ee122bb000ec1286aa01f6dd34c8e01fb1a2c730e723398c513093cdc2c8";
  const app = {
    ...stack, id: id(155), status: "Healthy", controlState: "Idle", stackSource: "WebEditor",
    platformId: platform.id, platformName: platform.name, platformType: platform.type,
    capabilities: { ...stack.capabilities, canApply: true },
    spec: {
      $type: "WebEditor", updateBehavior: "Notify", registryId: stack.spec.registryId,
      composeFile: `services:\n  proxy:\n    image: ${image}\n  web:\n    image: nginx:alpine`, buildImageBindings: [],
    },
    stackUpdateState: {
      $type: "WebEditor",
      recreateStackOnNewImageState: {
        autoUpdateStates: [
          { ...comparison, imageName: image, serviceName: "proxy", updateAvailable: true },
          { imageName: "nginx:alpine", serviceName: "web", currentDigest: webDigest, remoteDigest: webDigest, updateAvailable: false, lastCheckedAt },
        ],
      },
    },
  };
  const path = `/stacks/${app.id}`;
  routes[path] = routes[path + "/_cfg"] = app;
  routes[path + "/drift"] = routes[`/stacks/${stack.id}/drift`];
  routes[`/platforms/${platform.id}/security/workloads/Stack/${app.id}`] = {
    policy: { mode: "Disabled", protections: [], restrictLimits: false },
  };
  const catalog = routes["/stacks"];
  routes["/stacks"] = { ...catalog, stacks: [app] };
  await captureThemes("stacks", async (capture) => {
    await page.getByRole("button", { name: "Update Available" }).click();
    const details = page.getByRole("dialog", { name: "Update Available" });
    await expect(details.getByRole("group", { name: "web" })).toContainText("Up to date");
    await expect(details.getByText("proxy", { exact: true })).toBeVisible();
    await capture("stack-image-update", details);
  });
  routes["/stacks"] = catalog;
  await captureThemes(`stacks/edit/${app.id}#config`, async (capture) => {
    const policy = page.locator("fieldset").filter({ hasText: "Choose how to handle changes to service images" });
    await policy.scrollIntoViewIfNeeded();
    await policy.getByRole("combobox").click();
    const options = page.getByRole("listbox");
    await expect(options.getByText("Auto Deploy Services")).toBeVisible();
    await capture("stack-update-policy", options);
    await page.keyboard.press("Escape");
  });
}

export async function webhooks({ page, routes, stack, id, fixture, capturedAt, expect, captureThemes }) {
  const webhook = {
    enabled: true, provider: "GitHub", authScheme: "GitHubHmacSha256",
    hasSecret: true, branchFilter: "main", forceDeploy: false,
  };
  const path = `/stacks/${stack.id}`;
  routes[path] = routes[path + "/_cfg"] = { ...stack, spec: { ...stack.spec, webhook } };
  await captureThemes(`stacks/edit/${stack.id}#config`, async (capture) => {
    const config = page.locator("#webhook");
    await expect(config.getByText("Authentication")).toBeVisible();
    await capture("stack-webhook", config);
  });
  const activity = fixture("ActivityView", {
    id: id(160), eventType: "StackWebhookReceived", status: "Success",
    resourceType: "Stack", resourceId: stack.id, resourceName: stack.name,
    actorName: "System", actorType: "System", createdAt: new Date(capturedAt - 60000).toISOString(),
    info: {
      $type: "StackWebhookReceived", requestId: id(161), authType: "github", execution: "deploy",
      status: "queued", branch: "main", deliveryId: id(162), eventType: "push",
      repositoryFullName: "team/infrastructure", commitSha: "7935da45bb24e1f8009a6898a9dbb15a3011b0bd",
    },
  });
  routes["/activities"] = { pagedResult: { items: [activity], totalCount: 1, page: 1, pageSize: 20 } };
  routes[`/activities/${activity.id}`] = activity;
  await captureThemes("activities", async (capture) => {
    await page.getByRole("button", { name: /Stack Webhook Received/ }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog).toContainText("queued");
    await capture("webhook-activity", dialog.locator(".p-2").first());
  });
}

export async function adoption({ page, routes, platform, id, expect, captureThemes }) {
  routes[`/platforms/${platform.id}/security`] = {
    revision: 1, canManage: true, policy: { mode: "Disabled", protections: [], restrictLimits: false },
  };
  const containerId = id(163);
  routes[`/containers/${containerId}/adoption-draft`] = {
    source: {
      id: containerId, name: "/worker", platformId: platform.id, platformName: platform.name,
      dockerContainerId: "8a917bcc73d2", state: "Running",
    },
    draft: {
      name: "worker", platformId: platform.id, tagIds: [],
      spec: {
        image: { $type: "External", registryId: id(4), imageTag: "example/worker:1.0" },
        updateBehavior: "Disabled",
      },
    },
    issues: [{
      code: "SENSITIVE_ENVIRONMENT_VALUE_REQUIRED", severity: "Warning", fieldPath: "spec.environmentVariables.API_TOKEN",
      message: "Enter a value or binding for sensitive environment variable 'API_TOKEN'.",
    }],
    previewFingerprint: "demo-container", canImportSensitiveEnvironmentValues: true,
  };
  const secrets = page.getByRole("switch", { name: "Import detected values as Citadel secrets" });
  await captureThemes(`deployments/add?adoptFrom=${containerId}`, async (capture) => {
    await expect(secrets).toBeChecked();
    const notice = page.getByText("Adopt container", { exact: true }).locator("../../..");
    await capture("container-adoption", notice, secrets.locator(".."));
  });

  const name = "storefront";
  const path = `/platforms/${platform.id}/unmanaged-compose-projects/${name}`;
  const services = ["web", "cache"].map(serviceName => ({ name: serviceName, runtimeContainerCount: 1, definedInSource: true }));
  routes["/profile"].authorization.writableResourceTypes.push("Stack");
  routes[path] = {
    importKind: "ComposeProject", runtimeFingerprint: "demo-runtime", issues: [],
    source: {
      platformId: platform.id, platformName: platform.name, projectName: name,
      containerNames: ["storefront-web-1", "storefront-cache-1"], containerIds: ["web-1", "cache-1"], services,
    },
    draft: {
      name, platformId: platform.id, stackSource: "WebEditor", tagIds: [], driftPolicy: { mode: "Disabled" },
      spec: {
        $type: "WebEditor", updateBehavior: "Disabled", projectName: name,
        composeFile: [
          "services:", "  web:", "    image: example/storefront:1.0", "    environment:",
          '      TOKEN: ${APP_TOKEN}', "  cache:", "    image: redis:7-alpine",
        ].join("\n"),
      },
    },
  };
  // Only serve the read-only comparison. The actual import remains blocked.
  const preview = "**/api/v1" + path + "/import-draft";
  await page.route(preview, route => route.fulfill({ json: {
    previewFingerprint: "demo-preview", services, issues: [],
    canImportSensitiveEnvironmentValues: false, importableSensitiveEnvironmentNames: [],
  } }));
  await captureThemes(`stacks/add?importPlatform=${platform.id}&importProject=${name}&importKind=ComposeProject`, async (capture) => {
    if (await secrets.isChecked()) await secrets.click();
    await page.getByRole("button", { name: "Import Project", exact: true }).click();
    await expect(page.getByRole("heading", { name: "Confirm Import" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog")).toHaveCount(0);
    const comparison = page.getByText("Source comparison", { exact: true }).locator("../../..");
    await expect(comparison).toContainText("2 of 2");
    const notice = page.getByText("Import Compose project", { exact: true }).locator("../../..");
    await capture("compose-import", notice, comparison);
  });
  await page.unroute(preview);
}

export async function hostImport({ page, routes, platform, id, expect, captureThemes }) {
  const root = "/srv/citadel/stacks";
  const projects = {
    grafana: { services: 2, status: "Already managed" },
    immich: { services: 4, status: "Ready", containers: Array(4).fill("running") },
    miniflux: { services: 2, status: "Files only" },
    nextcloud: { services: 3, status: "Conflict" },
    paperless: { services: 3, status: "Ready", containers: Array(3).fill("running") },
    "uptime-kuma": { services: 1, status: "Ready", containers: ["exited"] },
  };
  const profile = routes["/profile"];
  routes["/profile"] = {
    ...profile,
    authorization: { ...profile.authorization, canCreateHostStack: true },
  };
  const discover = `**/api/v1/platforms/${platform.id}/host-stack-files`;
  const review = `**/api/v1/platforms/${platform.id}/host-stack-imports/review`;
  await page.route(discover, route => {
    expect(route.request().postDataJSON().action).toBe("Discover");
    return route.fulfill({ json: {
      discoveryConfigured: true, projectDirectories: [root],
      projects: Object.keys(projects).map(name => `${root}/${name}/compose.yaml`),
    } });
  });
  await page.route(review, route => {
    const project = route.request().postDataJSON().directory.split("/").at(-1);
    return route.fulfill({ json: {
      project, containers: [], ...projects[project], revision: project, previewFingerprint: project,
    } });
  });
  await captureThemes("stacks", async (capture) => {
    await page.getByRole("button", { name: "Import from host" }).click();
    const dialog = page.getByRole("dialog");
    for (const project of ["immich", "paperless", "uptime-kuma"]) {
      await dialog.getByRole("checkbox", { name: `Select ${project}` }).check();
    }
    const submit = dialog.getByRole("button", { name: "Import 3 Stacks" });
    await expect(submit).toBeEnabled();
    await expect(dialog.getByText("Conflict", { exact: true })).toBeVisible();
    await page.mouse.move(0, 0);
    await capture("host-import-projects", dialog);

    // Keep a partial response open in the browser. No import reaches Core.
    await page.evaluate(stackId => {
      const originalFetch = window.fetch;
      window.fetch = async (url, options) => {
        if (options?.method !== "POST" || new URL(url, location.href).pathname !== "/api/v1/stacks/import-host") {
          return originalFetch(url, options);
        }
        const events = [
          { index: 0, status: "Imported", stackId },
          { index: 1, status: "Importing" },
        ];
        return new Response(new ReadableStream({
          start(controller) {
            controller.enqueue(new TextEncoder().encode(JSON.stringify(events).slice(0, -1)));
            options.signal.addEventListener("abort", () => controller.close(), { once: true });
          },
        }));
      };
    }, id(164));
    await submit.click();
    await expect(dialog.getByText("Importing paperless…")).toBeVisible();
    await expect(dialog.getByText("Imported", { exact: true })).toBeVisible();
    await expect(dialog.getByText("Pending", { exact: true })).toBeVisible();
    await page.mouse.move(0, 0);
    await capture("host-import-progress", dialog);
  });
  await page.unroute(discover);
  await page.unroute(review);
  routes["/profile"] = profile;
}

export async function backblaze({ page, routes, lookups, platform, id, fixture, expect, captureThemes }) {
  const secrets = ["RESTIC_PASSWORD", "B2_KEY_ID", "B2_APPLICATION_KEY"].map(
    (name, i) => ({ id: id(801 + i), name, providerType: "InternalEncrypted" }),
  );
  const destination = {
    endpoint: "https://s3.us-west-002.backblazeb2.com",
    bucket: "example-team-backups",
    prefix: "citadel/uploads",
  };
  const repository = {
    ...routes["/backupRepositories"].repositories[0],
    id: id(804), name: "Backblaze uploads", controlState: "Idle",
    passwordSecretId: secrets[0].id,
    spec: {
      $type: "S3Compatible", ...destination, region: "us-west-002", bucketLookup: "Auto",
      accessKeySecretId: secrets[1].id, secretKeySecretId: secrets[2].id,
    },
  };
  const source = {
    $type: "DockerVolume", consistency: "Live", platformId: platform.id, volumeName: "app_uploads",
  };
  const policy = {
    ...routes[`/backupPolicies/${id(21)}`],
    id: id(805), name: "Uploads to B2", backupRepositoryId: repository.id, source,
    controlState: "Idle", cron: null, timeZone: null,
  };
  const run = {
    ...routes["/backupRuns"].runs[0],
    id: id(806), backupPolicyId: policy.id, backupRepositoryId: repository.id,
    policyNameSnapshot: policy.name, sourceSnapshot: source, items: [],
    resticSnapshotId: "d3b80a6f", filesProcessed: 48, bytesProcessed: 25165824, bytesAdded: 23101440,
    completedAt: "2026-01-01T08:00:14Z",
  };
  const capabilities = repository.capabilities;
  routes["/resourceBindings/global"] = { entries: [], capabilities };
  routes["/resourceBindings/secrets"] = { secrets: [], capabilities };
  routes["/credentials"] = { credentials: [], capabilities };
  routes["/backupPolicies"] = { policies: [], capabilities: policy.capabilities };
  routes["/backupRepositories"].repositories = [{ ...repository, status: "Uninitialized" }];
  const dialog = page.getByRole("dialog");
  await captureThemes("bindings", async (capture) => {
    await page.locator('[data-slot="data-table"]').getByRole("button", { name: "Add Binding" }).click();
    await page.getByRole("menuitem", { name: "Secret", exact: true }).click();
    await dialog.getByLabel("Binding name").fill(secrets[2].name);
    const value = dialog.getByLabel("Secret value");
    await expect(value).toHaveAttribute("type", "password");
    await value.fill("example-only");
    await value.blur();
    await expect(dialog.getByRole("button", { name: "Add secret" })).toBeEnabled();
    await capture("backblaze-secret", dialog);
  });

  // Show the saved global keys without submitting the form or storing any secret values.
  routes["/resourceBindings/secrets"] = { secrets, capabilities };
  routes["/resourceBindings/global"].entries = secrets.map((secret, i) => ({
    id: id(810 + i), name: secret.name, kind: "Secret", secretId: secret.id,
    secretDeliveryMode: "EnvironmentVariable", value: null,
  }));
  const size = page.viewportSize();
  await page.setViewportSize({ ...size, width: 1100 });
  await page.goto("about:blank");
  await captureThemes("bindings", async (capture) => {
    const table = page.locator('[data-slot="data-table"]');
    await expect(table.getByText("********", { exact: true })).toHaveCount(secrets.length);
    for (const secret of secrets) {
      await expect(table.getByRole("row").filter({ hasText: secret.name })).toBeVisible();
    }
    const header = page.getByRole("region", { name: "Bindings filters" }).locator("..");
    await capture("backblaze-bindings", header, table);
  });
  await page.setViewportSize(size);
  await captureThemes("backup-policies", async (capture) => {
    await page.getByRole("button", { name: "Add Repository" }).first().click();
    await dialog.getByRole("radio", { name: "S3-compatible" }).click();
    await dialog.getByRole("combobox", { name: "Storage provider" }).click();
    await page.getByRole("option", { name: "Backblaze B2" }).click();
    await dialog.getByPlaceholder("daily-core-backups").fill(repository.name);
    await dialog.getByPlaceholder("citadel-backups", { exact: true }).fill(destination.bucket);
    await dialog.getByPlaceholder("production/core").fill(destination.prefix);
    await dialog.getByPlaceholder("s3.us-west-002.backblazeb2.com").fill(destination.endpoint);
    for (const { name } of secrets) {
      await dialog.getByText("Select a stored secret").first().click();
      await page.getByRole("option", { name: `${name} · Citadel · Repository`, exact: true }).click();
      await expect(page.getByRole("listbox")).toHaveCount(0);
    }
    await expect(dialog.getByRole("button", { name: "Create repository" })).toBeEnabled();
    await capture("backblaze-repository", dialog);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await page.getByText(repository.name, { exact: true }).click();
    await dialog.getByText("Maintenance", { exact: true }).click();
    await expect(dialog.getByText("Initialize", { exact: true })).toBeVisible();
    await capture("backblaze-maintenance", dialog.locator("details").filter({ hasText: "Maintenance" }));
  });

  routes["/backupRepositories"].repositories = [repository];
  lookups.BackupRepository = [repository];
  routes[`/backupPolicies/${policy.id}`] = policy;
  routes[`/volumes/${platform.id}`] = {
    volumes: [fixture("VolumeView", { name: source.volumeName, driver: "local", platformId: platform.id })],
  };
  routes["/backupRuns"] = { runs: [run] };
  routes[`/backupRuns/${run.id}`] = run;
  routes[`/backupRuns/${run.id}/logs`] = { logs: "Snapshot saved." };
  // Keep the single-column form readable in the guide at normal zoom.
  await page.setViewportSize({ ...size, width: 940 });
  await captureThemes(`backup-policies/edit/${policy.id}#config`, async (capture) => {
    await expect(page.locator("#source")).toContainText(source.volumeName);
    await expect(page.locator("#destination")).toContainText(repository.name);
    await capture("backblaze-policy", page.locator("#source"), page.locator("#destination"));

    // Keep the sample response open while the sheet displays a partial Restic reading.
    // No run request leaves the browser. The context still blocks all real writes.
    await page.evaluate(({ policyId, runId, total }) => {
      const originalFetch = window.fetch;
      const path = `/api/v1/backupPolicies/${policyId}/run`;
      window.fetch = async (url, options) => {
        if (options?.method !== "POST" || new URL(url, location.href).pathname !== path) {
          return originalFetch(url, options);
        }
        options.signal.throwIfAborted();
        const status = {
          message_type: "status", percent_done: 0.625, files_done: 30,
          bytes_done: total * 0.625, total_bytes: total,
        };
        const events = [
          { runId, status: "Running", message: "Creating snapshot..." },
          { runId, stream: "stdout", message: JSON.stringify(status) },
        ];
        return new Response(new ReadableStream({
          start(controller) {
            controller.enqueue(new TextEncoder().encode(JSON.stringify(events).slice(0, -1)));
            options.signal.addEventListener("abort", () => controller.close(), { once: true });
          },
        }));
      };
    }, { policyId: policy.id, runId: run.id, total: run.bytesProcessed });
    await page.getByRole("button", { name: "Run", exact: true }).click();
    const transfer = dialog.getByRole("progressbar", { name: "Current transfer" });
    await expect(transfer).toHaveAttribute("aria-valuenow", "62");
    await expect(dialog.locator('[aria-current="step"]')).toContainText("Snapshot");
    await capture("backblaze-progress", dialog);
    await dialog.getByRole("button", { name: "Close", exact: true }).click();
    await expect(dialog).toHaveCount(0);
    await page.getByRole("tab", { name: "Runs" }).click();
    await page.getByTitle("View logs", { exact: true }).click();
    await expect(dialog.getByText("Available", { exact: true })).toBeVisible();
    // Let the top loading bar finish fading after the run and its logs load.
    await page.waitForTimeout(1400);
    await capture("backblaze-snapshot", dialog);
    await dialog.getByRole("button", { name: "Close", exact: true }).click();
    await page.getByTitle("Restore backup", { exact: true }).click();
    await dialog.getByLabel("Target Volume", { exact: true }).fill("app_uploads_check");
    await expect(dialog.getByRole("switch")).not.toBeChecked();
    await expect(dialog.getByRole("button", { name: "Restore", exact: true })).toBeEnabled();
    await capture("backblaze-restore", dialog);
  });
  await page.setViewportSize(size);
}

export async function upgrade({ page, routes, id, capturedAt, expect, captureThemes }) {
  const installedVersion = "0.1.9";
  const targetVersion = "0.1.10";
  const checkedAt = new Date(capturedAt - 300000).toISOString();
  const status = {
    instanceId: id(180), installedVersion, channel: "stable", checksAllowed: true, checksEnabled: true,
    lastAttempt: checkedAt, lastSuccess: checkedAt,
    databaseVersion: "19.1", databaseInstallation: "Bundled", databaseManaged: true,
    available: { version: targetVersion, releaseUrl: `https://github.com/Citadel-P/Citadel/releases/tag/v${targetVersion}` },
  };
  const targets = ["Production", "Staging"].map((name, i) => ({
    id: id(181 + i), name, kind: "Platform", nodes: 1, supported: true,
    installedVersion: "0.1.8", availableVersion: installedVersion, status: "Available",
  }));
  routes["/installation/settings"] = { updateChecksEnabled: true, updateChecksAllowed: true, updateCheckIntervalHours: 6 };
  routes["/updates"] = status;
  routes["/updates/agents"] = {
    targets, nextRun: new Date(capturedAt + 15 * 3600000).toISOString(),
    schedule: { enabled: true, includeCore: true, targets: [targets[0].id], cron: "0 3 * * *", timeZone: "UTC" },
  };
  const size = page.viewportSize();
  await page.setViewportSize({ width: 1160, height: size.height });
  const review = page.getByRole("button", { name: "Review and update" });
  const dialog = page.getByRole("dialog");
  const coreReview = "**/api/v1/updates/review";
  await page.route(coreReview, route => route.fulfill({
    json: { id: id(183), component: "Core", installedVersion, targetVersion },
  }));
  await captureThemes("updates", async (capture) => {
    await expect(review).toBeEnabled();
    await capture("upgrade-available", page.locator("#available-updates"));
    await capture("upgrade-schedule", page.locator("#scheduled-updates"));
    await review.click();
    await dialog.getByRole("button", { name: "Citadel Core" }).click();
    await expect(dialog.getByRole("button", { name: "Update and restart" })).toBeEnabled();
    await capture("upgrade-core", dialog);
    await dialog.getByRole("button", { name: "Cancel" }).click();
  });
  await page.unroute(coreReview);

  routes["/updates"] = { ...status, installedVersion: targetVersion, available: null };
  const pending = targets.map(target => ({ ...target, availableVersion: targetVersion }));
  routes["/updates/agents"].targets = pending;
  const agentReview = "**/api/v1/updates/agents/review";
  await page.route(agentReview, route => route.fulfill({ json: { id: id(184), targets: pending } }));
  await captureThemes("updates", async (capture) => {
    await review.click();
    await expect(dialog.getByRole("button", { name: "Update now" })).toBeEnabled();
    await capture("upgrade-agents", dialog);
    await dialog.getByRole("button", { name: "Cancel" }).click();
  });
  await page.unroute(agentReview);

  routes["/updates/agents"].targets = targets;
  await page.setViewportSize({ width: 940, height: size.height });
  for (const [phase, title, name] of [
    ["BackingUp", "Creating recovery checkpoint", "upgrade-progress"],
    ["RecoveryRequired", "Operator recovery required", "upgrade-recovery"],
  ]) {
    routes["/updates"] = {
      ...status, operation: { id: id(185), component: "Core", phase, version: targetVersion, updatedAt: checkedAt },
    };
    await captureThemes("updates", async (capture) => {
      const banner = page.getByText(title, { exact: true }).locator("../../..");
      await banner.getByTitle("Click to expand").click();
      await capture(name, banner);
    });
  }
  await page.evaluate(() => sessionStorage.removeItem("citadel-instance-update"));
  delete routes["/updates"];
  delete routes["/updates/agents"];
  delete routes["/installation/settings"];
  await page.setViewportSize(size);
}

const providerSlug = (method) => ({ VaultKvV2: "vault", SopsAge: "sops" })[method] ?? method.toLowerCase();

async function providerLogin({ page, routes, expect, captureThemes, fixture, capturedAt }, settings) {
  const size = page.viewportSize();
  const { method } = settings;
  const capabilities = { canRead: true, canWrite: true, canExecute: true };
  const credential = fixture("AuthorizedCredentialView", {
    usage: "SecretProvider", ...settings,
    createdAt: new Date(capturedAt).toISOString(), updatedAt: new Date(capturedAt).toISOString(),
    configured: true, canUse: true, canReplace: true, materialRevision: 1, rowVersion: 1, capabilities,
  });
  const writable = routes["/profile"].authorization.writableResourceTypes;
  if (!writable.includes("Credential")) writable.push("Credential");
  routes["/credentials"] = { credentials: [credential], capabilities };
  routes["/instance/tools/sops"] ??= { ready: false, canManage: true, state: "Not installed" };
  routes[`/credentials/${credential.id}/_cfg`] = credential;
  routes[`/credentials/${credential.id}/usage`] = [];
  await page.setViewportSize({ ...size, width: 660 });
  await captureThemes("credentials/add", async (capture) => {
    await page.getByLabel("Name", { exact: true }).fill(credential.name);
    await page.getByRole("combobox", { name: "Resource type" }).click();
    await page.getByRole("option", { name: /Secret Provider/ }).click();
    await page.getByRole("combobox", { name: "Method" }).click();
    const option = { VaultKvV2: /Vault \/ OpenBao/, SopsAge: "SOPS (age)" }[method] ?? method;
    await page.getByRole("option", { name: option }).click();
    await expect(page.getByRole("listbox")).toHaveCount(0);
    if (method === "SopsAge") {
      await expect(page.getByText("Upload keys.txt")).toBeVisible();
      await capture("sops-login", page.locator("#access"), page.locator("#login"));
      return;
    }
    if (method === "VaultKvV2") {
      await page.getByLabel("Destination", { exact: true }).fill(credential.destination);
      await expect(page.getByLabel("Mount path")).toHaveValue(credential.mountPath);
      await page.getByRole("checkbox", { name: /without encryption/ }).check();
    } else if (method === "Infisical") {
      await page.getByLabel("Destination", { exact: true }).fill(credential.destination);
      await page.getByLabel("Project ID", { exact: true }).fill(credential.project);
      await page.getByLabel("Environment slug", { exact: true }).fill(credential.environment);
    } else {
      await expect(page.getByLabel("Destination", { exact: true })).toHaveValue(credential.destination);
      await page.getByLabel("Project", { exact: true }).fill(credential.project);
      await page.getByLabel("Config", { exact: true }).fill(credential.config);
    }
    const loginFields = {
      Infisical: ["Client ID", "Client secret"],
      Doppler: ["Service Token"],
      VaultKvV2: ["Vault token"],
    };
    for (const label of loginFields[method]) {
      const field = page.getByLabel(label, { exact: true });
      await expect(field).toHaveAttribute("type", "password");
      await field.fill("example-only");
      await field.blur();
    }
    await expect(page.getByRole("button", { name: "Test connection" })).toBeEnabled();
    await capture(`${providerSlug(method)}-login`, page.locator("#access"), page.locator("#login"));
  });
  await page.setViewportSize({ ...size, width: 1280 });
  return credential;
}

async function providerBinding({ page, expect, captureThemes }, path, credential, name, secretKey, secretPath) {
  await captureThemes(path + "#bindings", async (capture) => {
    await page.getByRole("tab", { name: "Bindings" }).click();
    await page.getByRole("button", { name: "Add Binding" }).first().click();
    await page.getByRole("menuitem", { name: "Secret", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Add secret" });
    await dialog.getByLabel("Source", { exact: true }).click();
    const provider = credential.method === "VaultKvV2" ? "Vault / OpenBao" : credential.method;
    await page.getByText(`${provider} · ${credential.name}`, { exact: true }).click();
    await expect(page.locator('[data-slot="popover-content"]')).toHaveCount(0);
    if (credential.method === "Infisical") await dialog.getByPlaceholder("/").fill("/");
    if (secretPath) await dialog.getByPlaceholder("apps/api/prod").fill(secretPath);
    const key = dialog.getByPlaceholder("api_key");
    await key.fill(secretKey);
    const binding = dialog.getByLabel("Binding name");
    await expect(binding).toHaveValue(secretKey);
    await binding.fill(name);
    await binding.blur();
    await expect(dialog.getByRole("button", { name: "Test access" })).toBeEnabled();
    await capture(`${providerSlug(credential.method)}-binding`, dialog);
  });
}

export async function infisical(context) {
  const { page, routes, lookups, platform, id, fixture, capturedAt, expect, captureThemes } = context;
  const size = page.viewportSize();
  const credential = await providerLogin(context, {
    id: id(240), name: "infisical-test", method: "Infisical",
    destination: "https://app.infisical.com", project: id(241), environment: "dev",
  });
  const { capabilities } = credential;
  await captureThemes(`credentials/edit/${credential.id}`, async (capture) => {
    const details = page.getByLabel("Credential details");
    await expect(details).toContainText(credential.project);
    await capture("infisical-credential", page.locator("header").filter({ has: details }), page.locator("#authentication"));
  });

  const deployment = fixture("DeploymentView", {
    id: id(242), name: "infisical-test", status: "Created", controlState: "Idle", rowVersion: 1,
    platformId: platform.id, platformName: platform.name, platformStatus: "Online",
    capabilities: { ...capabilities, canApply: true, canViewResourceBindings: true },
    spec: { image: { $type: "External", registryId: id(4), imageTag: "nginx:alpine" }, networks: ["bridge"] },
  });
  routes[`/deployments/${deployment.id}`] = routes[`/deployments/${deployment.id}/_cfg`] = deployment;
  routes[`/resourceBindings/Deployment/${deployment.id}`] = { entries: [], effectiveEntries: [] };
  routes["/resourceBindings/secrets"] = { secrets: [], capabilities };
  routes[`/platforms/${platform.id}/security/workloads/Deployment/${deployment.id}`] = {
    policy: { mode: "Disabled", protections: [], restrictLimits: false },
  };
  const path = `deployments/edit/${deployment.id}`;
  lookups.Network = [{ id: id(246), name: "bridge" }];
  await providerBinding(context, path, credential, "MY_SECRET", "CITADEL_TEST_SECRET");

  const binding = { name: "MY_SECRET", scope: "Deployment", kind: "Secret", bindingId: id(243), secretRef: id(244) };
  lookups.ResourceBinding = [{ id: binding.bindingId, name: binding.name, binding }];
  deployment.spec.environmentVariables = ["MY_SECRET=${MY_SECRET}"];
  await page.goto("about:blank");
  await page.setViewportSize({ ...size, width: 1000 });
  await captureThemes(path + "#config", async (capture) => {
    const editor = page.getByRole("group", { name: "Environment editor" });
    await expect(editor.getByText("Secret", { exact: true })).toBeVisible();
    await expect(editor.locator(".view-lines")).toContainText("MY_SECRET=${MY_SECRET}");
    await capture("infisical-environment", editor);
  });

  deployment.status = "Healthy";
  deployment.imageName = "nginx:alpine";
  deployment.dockerContainerId = "f".repeat(64);
  deployment.latestActivityView = {
    id: id(245), status: "Failure", info: { $type: "DeploymentApplied" },
    createdAt: new Date(capturedAt - 60_000).toISOString(),
  };
  await page.goto("about:blank");
  await page.setViewportSize({ ...size, width: 720 });
  await captureThemes(path, async (capture) => {
    const warning = page.getByText("Previous deployment attempt failed", { exact: true });
    await page.getByRole("button", { name: /The container is currently healthy/ }).click();
    await capture("infisical-failure", warning.locator("../../.."));
  });
  await page.setViewportSize(size);
}

async function providerStack(context, credential, stackId, files = []) {
  const { routes, id } = context;
  const guide = await readFile(new URL(`../content/docs/guides/${providerSlug(credential.method)}.md`, import.meta.url), "utf8");
  const [, compose] = guide.match(/^```yaml\n([\s\S]*?)\n```$/m);
  const stack = project(context, stackId, compose, files);
  stack.name = credential.name;
  stack.status = "Created";
  stack.capabilities.canApply = true;
  stack.spec.registryId = id(4);
  routes[`/resourceBindings/Stack/${stackId}`] = { entries: [], effectiveEntries: [] };
  routes["/resourceBindings/secrets"] = { secrets: [], capabilities: credential.capabilities };
  return `stacks/edit/${stackId}`;
}

export async function doppler(context) {
  const { page, lookups, id, expect, captureThemes } = context;
  const size = page.viewportSize();
  const credential = await providerLogin(context, {
    id: id(250), name: "doppler-test", method: "Doppler",
    destination: "https://api.doppler.com", project: "citadel-test", config: "dev",
  });

  const path = await providerStack(context, credential, id(251));
  await providerBinding(context, path, credential, "DB_PASSWORD", "DATABASE_PASSWORD");

  const binding = { name: "DB_PASSWORD", scope: "Stack", kind: "Secret", bindingId: id(252), secretRef: id(253) };
  lookups.ResourceBinding = [{ id: binding.bindingId, name: binding.name, binding }];
  await page.goto("about:blank");
  await page.setViewportSize({ ...size, width: 1000 });
  await captureThemes(path + "#config", async (capture) => {
    const editor = page.locator("#manual_stack_source");
    await expect(editor.locator(".file-secret").first()).toBeVisible();
    await expect(editor.locator(".view-lines")).toContainText("${DB_PASSWORD}");
    await capture("doppler-compose", editor);
  });
  await page.setViewportSize(size);
}

export async function sops(context) {
  const { page, routes, id, expect, captureThemes } = context;
  const size = page.viewportSize();
  const tool = routes["/instance/tools/sops"] = {
    canManage: true, ready: false, state: "Not installed", approvedVersion: "3.13.3", architecture: "amd64",
  };
  routes["/instance/tools"] = [];
  await captureThemes("instance/tools", async (capture) => {
    await page.getByRole("button", { name: /Install v/ }).click();
    await capture("sops-install", page.getByRole("dialog", { name: "Install SOPS" }));
  });
  Object.assign(tool, { ready: true, state: "Installed", version: tool.approvedVersion, revision: "tool" });
  const credential = await providerLogin(context, {
    id: id(270), name: "sops-test", usage: "Sops", method: "SopsAge", destination: "",
  });
  const stackId = id(271);
  const file = {
    path: "demo.enc.env", project: true, kind: "Environment", revision: id(272),
    content: "APP_MODE=ENC[example]\nAPP_MESSAGE=ENC[example]\nsops_mac=ENC[example]",
  };
  const path = await providerStack(context, credential, stackId, [file]);
  const stack = routes[`/stacks/${stackId}`];
  stack.spec.sops = { files: [{ path: file.path }], credentialId: null };
  stack.needsSopsCredential = true;
  const names = ["APP_MODE", "APP_MESSAGE"];
  const review = "**/api/v1/stacks/sops";
  routes["/profile"].authentication.isSharedAccount = false;
  await page.route(review, route => {
    const { test, spec } = route.request().postDataJSON();
    return route.fulfill({ json: {
      files: [{
        path: file.path, role: "project", services: ["web"], encrypted: true, missing: false,
        names: test ? names : [], referencedNames: spec.sops?.approval ? names : [],
      }],
      revision: "inputs", needsReview: !spec.sops?.approval, approval: test ? "verified" : null,
    } });
  });
  await page.setViewportSize({ ...size, width: 1000 });
  const editor = page.locator("#manual_stack_source");
  await captureThemes(path + "#config", async (capture) => {
    await editor.getByRole("button", { name: file.path }).click();
    const toggle = editor.getByRole("switch", { name: "Compose interpolation" });
    await expect(toggle).toBeChecked();
    await capture("sops-upload", editor, editor.getByRole("button", { name: "Replace encrypted file" }).locator(".."));
  });
  await page.goto("about:blank");
  await captureThemes(path + "#bindings", async (capture) => {
    await page.getByRole("button", { name: "Add Binding" }).first().click();
    await page.getByRole("menuitem", { name: "Encrypted environment file (SOPS)" }).click();
    const dialog = page.getByRole("dialog", { name: "Add encrypted environment file" });
    await dialog.getByRole("combobox", { name: "Credential" }).click();
    await page.getByRole("option", { name: /sops-test/ }).click();
    await expect(dialog.getByText("Verified · 2 keys")).toBeVisible();
    await capture("sops-binding", dialog);
  });
  await page.goto("about:blank");
  stack.needsSopsCredential = false;
  Object.assign(stack.spec.sops, { credentialId: credential.id, approval: "verified", materialRevision: 1 });
  await captureThemes(path + "#config", async (capture) => {
    await expect(editor.locator(".file-secret").first()).toBeVisible();
    await editor.getByText("Variable references").click();
    await expect(editor.locator("details").getByText("SOPS")).toHaveCount(2);
    await capture("sops-compose", editor);
  });
  await page.unroute(review);
  await page.setViewportSize(size);
}

export async function vault(context) {
  const { page, routes, id, expect, captureThemes } = context;
  const size = page.viewportSize();
  const credential = await providerLogin(context, {
    id: id(260), name: "vault-test", method: "VaultKvV2",
    destination: "http://citadel-vault-test:8200", mountPath: "secret",
  });
  const stackId = id(261);
  const path = await providerStack(context, credential, stackId);
  const secret = {
    id: id(262), name: "DB_PASSWORD", global: false, revision: "source-1",
    credentialId: credential.id, credentialName: credential.name, providerType: "VaultCompatibleKvV2",
    externalPath: "citadel/database", externalKey: "PASSWORD", externalVersion: null,
  };
  await providerBinding(context, path, credential, secret.name, secret.externalKey, secret.externalPath);

  const entries = [{
    id: id(263), scope: "Stack", resourceId: stackId, kind: "Secret", name: secret.name,
    secretId: secret.id, isInherited: false, revision: "binding-1", secretRevision: secret.revision,
  }];
  routes[`/resourceBindings/Stack/${stackId}`] = { entries, effectiveEntries: entries };
  routes["/resourceBindings/secrets"] = { secrets: [secret], capabilities: credential.capabilities };
  await page.goto("about:blank");
  await captureThemes(path + "#bindings", async (capture) => {
    const row = page.getByRole("row").filter({ hasText: secret.name });
    await row.getByRole("button", { name: "Open menu" }).click();
    await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Edit secret" });
    await expect(dialog.getByPlaceholder("apps/api/prod")).toHaveValue(secret.externalPath);
    await expect(dialog.getByPlaceholder("api_key")).toHaveValue(secret.externalKey);
    const version = dialog.getByPlaceholder("Latest");
    await version.fill("1");
    await version.blur();
    await expect(dialog.getByRole("button", { name: "Save" })).toBeEnabled();
    await capture("vault-version", dialog);
  });
  await page.setViewportSize(size);
}

export async function registry({ page, routes, lookups, platform, id, fixture, expect, captureThemes }) {
  const size = page.viewportSize();
  const host = "registry.example.com:5000";
  const writable = routes["/profile"].authorization.writableResourceTypes;
  if (!writable.includes("Registry")) writable.push("Registry");
  const credential = {
    id: id(910), name: "registry-drill", usage: "Registry", method: "Custom", destination: host, canUse: true,
  };
  routes["/credentials"] = { credentials: [credential], capabilities: platform.capabilities };
  await page.setViewportSize({ ...size, width: 940 });
  await captureThemes("registries/add", async (capture) => {
    await page.getByRole("combobox", { name: "Provider" }).click();
    await page.getByRole("option", { name: "Custom" }).click();
    await page.getByRole("textbox", { name: "Registry host" }).fill(host);
    await page.getByLabel("Credential", { exact: true }).click();
    await page.getByRole("option", { name: /registry-drill/ }).click();
    await expect(page.locator("#authentication")).toContainText(credential.name);
    await capture("registry-connection", page.locator('[id="configuration.$type"]'), page.locator("#authentication"));
  });

  const replacement = { ...platform, id: id(911), name: "Recovery Docker", address: "https://recovery.example.com:7443" };
  routes[`/platforms/${replacement.id}`] = replacement;
  routes["/platforms"].platforms.push(replacement);
  lookups.Platform.push(replacement);
  const repository = { ...routes["/backupRepositories"].repositories[0], name: "Registry backups" };
  routes["/backupRepositories"].repositories = [repository];
  lookups.BackupRepository = [repository];
  const source = { $type: "DockerVolume", consistency: "Live", platformId: platform.id, volumeName: "registry_data" };
  const policy = {
    ...routes[`/backupPolicies/${id(21)}`],
    id: id(912), name: "Registry data", backupRepositoryId: repository.id, source,
    controlState: "Idle", cron: null, timeZone: null,
  };
  routes[`/backupPolicies/${policy.id}`] = policy;
  routes[`/volumes/${platform.id}`] = {
    volumes: [fixture("VolumeView", { name: source.volumeName, driver: "local", platformId: platform.id })],
  };
  const run = {
    ...routes["/backupRuns"].runs[0], id: id(913), backupPolicyId: policy.id, backupRepositoryId: repository.id,
    policyNameSnapshot: policy.name, sourceSnapshot: source, items: [], resticSnapshotId: "2577d098",
  };
  routes["/backupRuns"] = { runs: [run] };
  await captureThemes(`backup-policies/edit/${policy.id}#config`, async (capture) => {
    await expect(page.locator("#source")).toContainText(source.volumeName);
    await expect(page.locator("#destination")).toContainText(repository.name);
    await capture("registry-policy", page.locator("#source"), page.locator("#destination"));
    await page.getByRole("tab", { name: "Runs" }).click();
    await page.getByTitle("Restore backup", { exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Restore Volume" });
    await dialog.getByLabel("Target Platform").click();
    await page.getByRole("option", { name: replacement.name }).click();
    await dialog.getByLabel("Target Volume", { exact: true }).fill("registry_data_recovered");
    await expect(dialog.getByRole("switch")).not.toBeChecked();
    await expect(dialog.getByRole("button", { name: "Restore", exact: true })).toBeEnabled();
    await capture("registry-restore", dialog);
  });
  await page.setViewportSize(size);
}

export async function fleet({ page, routes, platform, id, fixture, capturedAt, expect, captureThemes }) {
  const size = page.viewportSize();
  const sites = [
    {
      name: "branch-office", connectorType: "EdgeAgent", address: "", tag: "Office", color: "#ede9fe",
      cpuUsage: 6, memoryUsage: 24, diskUsage: 37,
    },
    {
      name: "dev-local", connectorType: "Local", address: "unix:///var/run/docker.sock",
      tag: "Development", color: "#dcfce7", cpuUsage: 9, memoryUsage: 18, diskUsage: 22,
    },
    {
      name: "prod-vps", connectorType: "Agent", address: "https://prod.example.com:9000",
      tag: "Production", color: "#dbeafe", cpuUsage: 14, memoryUsage: 31, diskUsage: 43,
    },
  ];
  const tags = sites.map(({ tag: name, color }, i) => fixture("AuthorizedTagView", {
    id: id(920 + i), name, color, normalizedName: name.toLowerCase(),
  }));
  const platforms = sites.map(({ name, connectorType, address, cpuUsage, memoryUsage, diskUsage }, i) => ({
    ...platform, id: id(930 + i), name, connectorType, address, tags: [tags[i]],
    serverVersion: "29.8.1", agentVersion: connectorType === "Local" ? null : routes["/application/info"].version,
    imageCount: 6, networkCount: 4, volumeCount: 2, stackCount: 1,
    stackStatusCounts: fixture("WorkloadStatusCounts", { total: 1, healthy: 1 }),
    platformDescriptor: {
      $type: "Docker", daemonId: id(940 + i), operatingSystem: "Ubuntu 24.04 LTS",
      architecture: "x86_64", containerCount: 3, containersRunning: 3, containersStopped: 0, containersPaused: 0,
    },
    stats: [fixture("PlatformStatView", {
      cpuUsage, memoryUsage, diskUsage, diskTotalBytes: 100 * 1024 ** 3, diskUsedBytes: diskUsage * 1024 ** 3,
      created: capturedAt / 1000,
    })],
  }));
  routes["/tags"] = { tags, capabilities: platform.capabilities };
  routes["/platforms"] = { platforms, capabilities: platform.capabilities };
  await page.setViewportSize({ ...size, width: 1360 });
  await captureThemes("platforms", async (capture) => {
    const card = (name) => page.getByRole("link", { name, exact: true }).locator("xpath=ancestor::section[1]");
    const prod = card("prod-vps");
    // Pinning persists in this browser when the second theme loads.
    const menu = prod.getByRole("button", { name: "Open menu" });
    await menu.click();
    await page.getByRole("menuitem", { name: /Pin to top|Unpin/ }).waitFor();
    const pin = page.getByRole("menuitem", { name: "Pin to top" });
    if (await pin.isVisible()) await pin.click();
    else await page.keyboard.press("Escape");
    await page.getByRole("menu").waitFor({ state: "hidden" });
    await menu.blur();
    await expect(page.locator('a[href^="/platforms/edit/"]').first()).toHaveText("prod-vps");
    await capture("fleet-platforms", prod, card("dev-local"));
  });

  const branch = platforms[0];
  const alert = fixture("AlertEventView", {
    id: id(950), alertRuleId: id(951), type: "PlatformUnreachable", severity: "Critical", status: "Active",
    resourceType: "Platform", resourceId: branch.id, resourceName: branch.name, resourcePath: `/platforms/edit/${branch.id}`,
    message: "Could not synchronize platform 'branch-office': Unavailable: Platform health checks failed",
    createdAt: new Date(capturedAt - 60000).toISOString(), updatedAt: new Date(capturedAt - 60000).toISOString(),
  });
  routes["/alertEvents"] = { pagedResult: { items: [alert], totalCount: 1, page: 1, pageSize: 20 } };
  await captureThemes("alerts", async (capture) => {
    const table = page.locator('[data-slot="data-table"]');
    await expect(table).toContainText(branch.name);
    await capture("fleet-alert", table);
  });
  await page.setViewportSize(size);
}

export async function build({ page, routes, lookups, platform, id, fixture, expect, captureThemes }) {
  const builder = { ...platform, id: id(954), name: "Build Docker", connectorType: "Local", address: "", agentVersion: null };
  routes["/platforms"].platforms.push(builder);
  const registry = { id: id(950), name: "private-images" };
  lookups.Registry.push(registry);
  const project = fixture("AuthorizedProject", {
    id: id(951), name: "maintenance-page", enabled: true, gitRepositoryId: id(3),
    branch: "main", contextPath: ".", dockerfilePath: "Dockerfile",
    builderKind: "Platform", platformId: builder.id, pushToRegistry: true,
    registryId: registry.id, imageRepository: "ops/maintenance", tagTemplates: ["{branch}-{shortSha}"],
    timeoutSeconds: 1800, retentionRunCount: 20, controlState: "Idle", capabilities: platform.capabilities,
  });
  const sha = "a1b2c3d4e5f6789012345678901234567890abcd";
  const run = fixture("BuildRunView", {
    id: id(952), buildProjectId: project.id, projectNameSnapshot: project.name,
    branch: project.branch, resolvedCommitSha: sha, status: "Succeeded", trigger: "Manual",
    registryHost: "registry.example.com:5000", imageRepository: project.imageRepository,
    imageReferences: [`registry.example.com:5000/${project.imageRepository}:main-${sha.slice(0, 12)}`],
    queuedAt: "2026-10-18T11:54:00Z", startedAt: "2026-10-18T11:54:01Z",
    completedAt: "2026-10-18T11:54:25Z", exitCode: 0,
  });
  routes[`/buildProjects/${project.id}`] = { ...project, latestRun: run };
  routes["/buildAgentPools"] = { pools: [] };
  routes["/resourceBindings/secrets"] = { secrets: [] };
  routes[`/gitRepositories/${project.gitRepositoryId}/branches`] = {
    branches: [{ branch: project.branch, commitSha: sha }],
  };
  routes["/buildRuns"] = { runs: [run] };
  await captureThemes(`builds/edit/${project.id}#config`, async (capture) => {
    await expect(page.locator("#runner")).toContainText(registry.name);
    await capture("build-output", page.locator("#runner"));
    await page.getByRole("tab", { name: "Runs" }).click();
    const runs = page.getByRole("tabpanel", { name: "Runs" });
    await expect(runs).toContainText(sha.slice(0, 12));
    await capture("build-run", runs);
  });
}

export async function teamAccess({ page, routes, stack, id, fixture, expect, captureThemes }) {
  const team = fixture("TeamView", {
    id: id(953), name: "Storefront support", isEnabled: true,
    resourceAccesses: [{
      resourceType: "Stack", resourceId: stack.id, resourceName: stack.name,
      permissionLevel: "Read", specificPermissions: ["Logs"],
    }],
  });
  routes[`/teams/${team.id}`] = team;
  await captureThemes(`access/teams/edit/${team.id}#config`, async (capture) => {
    await page.getByRole("button", { name: "Grant Access", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Resource Overrides" });
    await dialog.getByRole("combobox").first().click();
    await page.getByRole("option", { name: "Stack", exact: true }).click();
    const row = dialog.getByRole("row").filter({ hasText: stack.name });
    await expect(row).toContainText("Read");
    await expect(row).toContainText("Logs");
    await capture("team-stack-logs", dialog);
  });
}

export async function edgeSecurity({ page, routes, platform, id, capturedAt, expect, captureThemes }) {
  const edge = { ...platform, id: id(955), name: "Office", connectorType: "EdgeAgent", address: "" };
  const path = `/platforms/${edge.id}`;
  routes[path] = edge;
  routes[path + "/security"] = {
    revision: 1, canManage: true, policy: { mode: "Disabled", protections: [], restrictLimits: false },
    edgeConnection: {
      connectedAt: new Date(capturedAt - 3600000).toISOString(),
      protocolVersion: 3,
      transport: { kind: "Tls", version: "TLS 1.3", keyExchange: "X25519MLKEM768", cipher: "TLS_AES_256_GCM_SHA384" },
    },
  };
  routes[path + "/security/hostUpdates"] = null;
  routes[path + "/security/overrides"] = { canEdit: true, items: [] };
  await captureThemes(`platforms/edit/${edge.id}#security`, async (capture) => {
    const group = page.getByText("X25519MLKEM768", { exact: true });
    await expect(group).toBeVisible();
    await expect(page.getByText("Hybrid (PQC)", { exact: true })).toBeVisible();
    await capture("edge-hybrid-tls", group.locator("xpath=ancestor::section[1]"));
  });
}
