import { readFile } from "node:fs/promises";

export function registerFiles(routes, stackId, files) {
  routes[`/stacks/${stackId}/files`] = url => {
    const revision = url.searchParams.get("revision");
    if (revision) return files.filter(file => file.revision === revision);
    return files.map(({ path, kind, revision, project }) => ({ path, kind, revision, project }));
  };
}

export function project({ routes, stack, platform }, stackId, composeFile, files) {
  const path = `/stacks/${stackId}`;
  routes[path] = routes[path + "/_cfg"] = {
    ...stack, id: stackId, stackSource: "WebEditor", status: "Healthy", controlState: "Idle",
    platformId: platform.id, platformName: platform.name, platformType: platform.type,
    capabilities: { ...stack.capabilities, canViewResourceBindings: true, canWriteFiles: true, canRevealPrivateEnvFiles: true },
    spec: { $type: "WebEditor", composeFile, fileSetId: stackId, updateBehavior: "Notify", buildImageBindings: [] },
  };
  routes[path + "/drift"] = routes[`/stacks/${stack.id}/drift`];
  routes[`/platforms/${platform.id}/security/workloads/Stack/${stackId}`] =
    routes[`/platforms/${stack.platformId}/security/workloads/Stack/${stack.id}`];
  registerFiles(routes, stackId, files);
  return routes[path];
}

// The examples in the Web Editor and Variables and secrets guides.
export async function captureWorkloadFiles({ page, expect, captureThemes, routes, lookups, stack, platform, id }) {
  const secretId = id(96);
  const apiId = id(91);
  const webId = id(92);
  const host = { name: "DB_HOST", scope: "Global", kind: "Variable", bindingId: id(93) };
  const password = {
    name: "POSTGRES_PASSWORD", scope: "Stack", kind: "Secret", bindingId: id(94), secretRef: secretId,
  };
  const mode = { name: "APP_MODE", scope: "Stack", kind: "Variable", bindingId: id(95) };
  const entries = [
    { name: "APP_ENV", value: "production", kind: "Variable", id: id(97) },
    { name: "IMAGE_TAG", value: "1.4.2", kind: "Variable", id: id(98) },
    { name: password.name, kind: password.kind, id: password.bindingId, secretDeliveryMode: "EnvironmentVariable", secretId },
  ].map(entry => ({ ...entry, scope: "Stack", resourceId: apiId, isInherited: false }));
  const inherited = { id: host.bindingId, name: host.name, kind: host.kind, scope: host.scope, value: "db", isInherited: true };
  routes[`/resourceBindings/Stack/${apiId}`] = { entries, effectiveEntries: [...entries, inherited] };
  routes["/resourceBindings/secrets"] = {
    secrets: [{ id: secretId, name: password.name, providerType: "InternalEncrypted" }],
    capabilities: { canRead: true, canWrite: true },
  };

  project({ routes, stack, platform }, webId, [
    'services:',
    '  web:',
    '    image: caddy:${TAG}',
    '    env_file: [./env/web.env]',
    '    environment:',
    '      APP_MODE: ${APP_MODE}',
    '    volumes:',
    '      - ./Caddyfile:/etc/caddy/Caddyfile:ro',
  ].join("\n"), [
    { path: ".env", kind: "Environment", revision: id(101), project: true, content: "TAG=2-alpine" },
    { path: "env/web.env", kind: "Environment", revision: id(102), project: false, content: "APP_MODE=development" },
    { path: "Caddyfile", kind: "Config", revision: id(103), project: false, content: ":80 {\n  file_server\n}" },
  ]);
  project({ routes, stack, platform }, apiId, [
    'services:',
    '  api:',
    '    image: example/api:1.0',
    '    env_file: [./env/api.env]',
    '  worker:',
    '    image: example/worker:1.0',
  ].join("\n"), [{
    path: "env/api.env", kind: "Environment", revision: id(104), project: false,
    content: 'APP_ENV=production\nDB_HOST=${DB_HOST}\nDB_PORT=5432\nDB_PASSWORD=${POSTGRES_PASSWORD}',
    bindings: [host, { ...password, destinations: ["DB_PASSWORD"] }],
  }]);

  const editor = page.locator("#manual_stack_source");
  const button = name => editor.getByRole("button", { name, exact: true });
  const references = bindings => bindings.map(binding => ({ id: binding.bindingId, name: binding.name, binding }));
  lookups.ResourceBinding = references([mode]);
  await captureThemes(`stacks/edit/${webId}#config`, async (capture) => {
    await button(".env").click();
    await expect(editor.locator(".view-lines")).toContainText("2-alpine");
    await button("compose.yml").click();
    await expect(editor.locator(".file-env").first()).toBeVisible();
    await expect(editor.locator(".file-variable").first()).toBeVisible();
    await expect(editor.locator(".squiggly-warning, .squiggly-error")).toHaveCount(0);
    await capture("compose-references", editor);
  });

  lookups.ResourceBinding = references([host, password]);
  await captureThemes(`stacks/edit/${apiId}#config`, async (capture) => {
    await button("env/api.env").click();
    await expect(editor.getByText("Linked to Citadel")).toBeVisible();
    await expect(editor.locator(".file-secret").first()).toBeVisible();
    await capture("private-env", editor);

    await page.getByRole("tab", { name: "Bindings" }).click();
    const panel = page.getByRole("tabpanel", { name: "Bindings" });
    await panel.getByRole("radio", { name: "All 4" }).click();
    await expect(panel.getByText(host.name)).toBeVisible();
    await expect(panel.getByRole("row").filter({ hasText: password.name })).toContainText("Citadel");
    await expect(panel.getByText("********")).toBeVisible();
    await capture("stack-bindings", panel);
  });
}

export async function captureStackTutorial(context) {
  const { page, expect, captureThemes, routes, lookups, id } = context;
  const guide = await readFile(new URL("../content/docs/guides/advanced-stack-configuration.md", import.meta.url), "utf8");
  const [compose, stage, env, html] = Array.from(guide.matchAll(/^```(?:yaml|dotenv|html)\n([\s\S]*?)\n```$/gm), match => match[1]);
  const stackId = id(190);
  const title = { name: "DEMO_TITLE", scope: "Stack", kind: "Variable", bindingId: id(191) };
  const level = { name: "DEMO_LOG_LEVEL", scope: "Stack", kind: "Variable", bindingId: id(192) };
  const password = {
    name: "DEMO_PASSWORD", scope: "Stack", kind: "Secret", bindingId: id(193), secretRef: id(194),
  };
  const entries = [
    { id: title.bindingId, name: title.name, kind: title.kind, value: "Citadel Files Test" },
    { id: level.bindingId, name: level.name, kind: level.kind, value: "debug" },
    { id: password.bindingId, name: password.name, kind: password.kind, secretDeliveryMode: "EnvironmentVariable", secretId: password.secretRef },
  ].map(entry => ({ ...entry, scope: "Stack", resourceId: stackId, isInherited: false }));
  lookups.ResourceBinding = [title, level, password].map(binding => ({ id: binding.bindingId, name: binding.name, binding }));
  routes[`/resourceBindings/Stack/${stackId}`] = { entries, effectiveEntries: entries };
  routes["/resourceBindings/secrets"] = {
    secrets: [{ id: password.secretRef, name: password.name, providerType: "InternalEncrypted" }],
    capabilities: { canRead: true, canWrite: true },
  };
  const tutorial = project(context, stackId, compose, [
    { path: ".env", kind: "Environment", revision: id(195), project: true, content: stage },
    { path: "app.env", kind: "Environment", revision: id(196), project: false, content: env },
    { path: "index.html", kind: "Config", revision: id(197), project: false, content: html, bindings: [title, level] },
  ]);
  tutorial.name = "stack-files-test";
  tutorial.capabilities.canApply = true;
  tutorial.capabilities.canOpenTerminal = true;
  tutorial.capabilities.canViewLogs = true;
  routes[`/stacks/${stackId}/data`] = {
    containers: [{
      id: "815a45ce1b27", name: "stack-files-test-web-1", stackId, state: "Running", image: "nginx:alpine",
      capabilities: { canOpenTerminal: true },
      ports: { "80/tcp": [{ hostIp: "127.0.0.1", hostPort: "18085" }] },
      containerStat: { cpuUsage: 0.1, memoryActive: 8 * 1024 ** 2, memoryLimit: 16 * 1024 ** 3 },
    }],
  };
  tutorial.spec.updateBehavior = "Disabled";
  tutorial.spec.registryId = id(4);

  const editor = page.locator("#manual_stack_source");
  const tab = name => editor.getByRole("button", { name, exact: true });
  const interpolation = editor.getByRole("switch", { name: "Compose interpolation" });
  const path = `stacks/edit/${stackId}#config`;
  await captureThemes(path, async (capture) => {
    await tab(".env").click();
    await expect(interpolation).toBeChecked();
    await expect(editor.locator(".view-lines")).toContainText("staging");
    await capture("stack-tutorial-stage", editor);
    await tab("compose.yml").click();
    await expect(editor.locator(".file-env").first()).toBeVisible();
    await capture("stack-tutorial-compose", editor);
    await tab("app.env").click();
    await expect(interpolation).not.toBeChecked();
    await expect(editor.getByRole("button", { name: "Link all (2)" })).toBeVisible();
    await expect(editor.getByText("Used by web")).toBeVisible();
    await capture("stack-tutorial-env", editor);
    await tab("index.html").click();
    await expect(editor.getByText("Linked to Citadel")).toBeVisible();
    await expect(editor.locator(".file-variable").first()).toBeVisible();
    await capture("stack-tutorial-html", editor);

    await page.getByRole("tab", { name: "Bindings" }).click();
    const panel = page.getByRole("tabpanel", { name: "Bindings" });
    await expect(panel.getByRole("row").filter({ hasText: password.name })).toContainText("Citadel");
    await expect(panel.getByText("********")).toBeVisible();
    await capture("stack-tutorial-bindings", panel);

    await page.getByRole("tab", { name: "Services", exact: true }).click();
    const services = page.getByRole("tabpanel", { name: "Services" });
    await expect(services.getByText("18085", { exact: true })).toBeVisible();
    await services.getByRole("combobox", { name: "Stack view" }).click();
    await page.getByRole("option", { name: "Terminal" }).click();
    await services.getByRole("combobox", { name: "Shell" }).click();
    await page.getByRole("option", { name: "sh", exact: true }).click();
    await expect(services.getByRole("button", { name: "Connect", exact: true })).toBeEnabled();
    await page.mouse.move(0, 0);
    await capture("stack-tutorial-terminal", services);

    const dark = await page.locator("html").evaluate(el => el.classList.contains("dark"));
    await page.goto("about:blank");
    await page.emulateMedia({ colorScheme: dark ? "dark" : "light" });
    const viewport = page.viewportSize();
    await page.setViewportSize({ width: 720, height: 400 });
    await page.setContent(html.replaceAll("${DEMO_TITLE}", entries[0].value).replaceAll("${DEMO_LOG_LEVEL}", entries[1].value));
    await expect(page.getByRole("heading")).toHaveText("Citadel Files Test");
    await expect(page.getByText("Log level: debug")).toBeVisible();
    await capture("stack-tutorial-result", page.locator("html"));
    await page.setViewportSize(viewport);
    await page.emulateMedia({ colorScheme: "light" });
  });

  tutorial.bindingStatus = "Changed";
  tutorial.hasPendingDesiredChanges = true;
  entries[1].value = "info";
  await captureThemes(path, async (capture) => {
    const redeploy = page.getByRole("button", { name: "Redeploy", exact: true });
    const notice = page.getByText("Redeployment required", { exact: true });
    await expect(redeploy).toBeEnabled();
    await expect(notice).toBeVisible();
    await capture("stack-tutorial-redeploy", page.locator("header").filter({ has: redeploy }), notice.locator("../../.."));
  });
}
