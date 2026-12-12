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

export async function updates({ page, routes, stack, platform, id, capturedAt, expect, captureThemes }) {
  const app = {
    ...stack, id: id(155), status: "Healthy", controlState: "Idle", stackSource: "WebEditor",
    platformId: platform.id, platformName: platform.name, platformType: platform.type,
    capabilities: { ...stack.capabilities, canApply: true },
    spec: {
      $type: "WebEditor", updateBehavior: "Notify", registryId: stack.spec.registryId,
      composeFile: "services:\n  web:\n    image: nginx:stable-alpine", buildImageBindings: [],
    },
    stackUpdateState: {
      $type: "WebEditor",
      recreateStackOnNewImageState: {
        autoUpdateStates: [{
          imageName: "nginx:stable-alpine", serviceName: "web",
          currentDigest: "sha256:" + "839c145a".repeat(8), remoteDigest: "sha256:" + "e48a729b".repeat(8),
          updateAvailable: true, lastCheckedAt: new Date(capturedAt).toISOString(),
        }],
      },
    },
  };
  const path = `/stacks/${app.id}`;
  routes[path] = routes[path + "/_cfg"] = app;
  routes[path + "/drift"] = routes[`/stacks/${stack.id}/drift`];
  routes[`/platforms/${platform.id}/security/workloads/Stack/${app.id}`] = {
    policy: { mode: "Disabled", protections: [], restrictLimits: false },
  };
  await captureThemes(`stacks/edit/${app.id}#config`, async (capture) => {
    const notice = page.getByText("Image update available", { exact: true }).locator("../../..");
    await expect(notice).toContainText("nginx:stable-alpine");
    await capture("stack-image-update", notice);
    const policy = page.locator("fieldset").filter({ hasText: "Choose how to handle newer registry images" });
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
