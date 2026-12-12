export function registerFiles(routes, stackId, files) {
  routes[`/stacks/${stackId}/files`] = url => {
    const revision = url.searchParams.get("revision");
    if (revision) return files.filter(file => file.revision === revision);
    return files.map(({ path, kind, revision, project }) => ({ path, kind, revision, project }));
  };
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
  routes[`/resourceBindings/Stack/${apiId}`] = { entries, effectiveEntries: entries };
  routes["/resourceBindings/secrets"] = {
    secrets: [{ id: secretId, name: "prod-db-password" }], capabilities: { canWrite: true },
  };

  function project(stackId, composeFile, files) {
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
  }
  project(webId, [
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
  project(apiId, [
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
    await expect(panel.getByText("prod-db-password")).toBeVisible();
    await expect(panel.getByText("********")).toBeVisible();
    await capture("stack-bindings", panel);
  });
}
