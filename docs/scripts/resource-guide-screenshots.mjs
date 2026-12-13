export function prepareSecurity({ routes, platform, id, capturedAt }) {
  platform.platformDescriptor = { ...platform.platformDescriptor, $type: "DockerSwarm" };
  const path = `/platforms/${platform.id}/security`;
  const policy = {
    mode: "Evaluate",
    protections: [
      "Privileged", "EngineControlMount", "HostNamespaces", "HostDevices",
      "HostStorage", "AdditionalCapabilities", "ConfinementOverride", "UnsafeSysctls",
    ],
    restrictLimits: false,
  };
  const service = { kind: "SwarmService", id: id(110), name: "Storefront API", count: 1 };
  routes[path] = { revision: 1, canManage: true, policy };
  const latest = new Date(capturedAt - 3 * 60_000).toISOString();
  const nextAt = new Date(capturedAt + 12 * 60_000).toISOString();
  routes[path + "/findings"] = {
    affected: 1, items: [], unevaluated: 0,
    runtime: {
      total: 3, drafts: 0, complete: 3, deviations: 1, nextAt, latest,
      items: [{
        resourceType: service.kind, resourceId: service.id, name: service.name, state: "Current", template: true,
        validUntil: nextAt,
        findings: ["No-new-privileges is off in the Service template."],
      }],
    },
  };
  routes[path + "/hostUpdates"] = null;
  routes[path + "/overrides"] = { canEdit: true, items: [service] };
  routes[path + "/workloads/SwarmService/" + service.id + "/overrides"] = {
    revision: 2, canEdit: true, canReset: true, platform: policy,
    policy: { ...policy, protections: [...policy.protections, "NoNewPrivileges"] },
    overrides: { protections: { NoNewPrivileges: "On" } },
  };
}

export async function captureSecurity({ page, routes, platform, id, expect, captureThemes, capturedAt }) {
  prepareSecurity({ routes, platform, id, capturedAt });
  await captureThemes(`platforms/edit/${platform.id}#security`, async (capture) => {
    const protections = page.locator("section").filter({ has: page.getByRole("combobox", { name: "Policy mode" }) }).last();
    await expect(protections).toContainText("Evaluate");
    await protections.getByRole("button", { name: /Container privileges/ }).click();
    await expect(protections.getByText("Require no-new-privileges")).toBeVisible();
    await capture("platform-protections", protections);

    const findings = page.locator("section").filter({ has: page.getByRole("button", { name: "Run now" }) }).last();
    await expect(findings).toContainText("Next run in 12 min");
    await findings.getByRole("button", { name: "Policy findings for Storefront" }).click();
    await expect(findings.getByText(/No-new-privileges is off/)).toBeVisible();
    await capture("runtime-findings", findings);

    await page.getByRole("button", { name: "Edit overrides for Storefront API" }).click();
    const dialog = page.getByRole("dialog");
    const rule = page.getByRole("radiogroup", { name: "Require no-new-privileges" });
    await expect(rule.getByRole("radio", { name: "On" })).toBeChecked();
    await capture("workload-override", dialog.locator("section").filter({ has: rule }));
  });
}

export async function captureDeployment({ page, lookups, id, expect, captureThemes }) {
  const binding = { name: "API_HOST", scope: "Global", kind: "Variable", bindingId: id(111) };
  lookups.ResourceBinding = [{ id: binding.bindingId, name: binding.name, binding }];
  await captureThemes("deployments/add", async (capture) => {
    const button = name => page.getByRole("button", { name, exact: true });
    const environment = page.getByRole("group", { name: "Environment editor" });
    await environment.getByLabel("Upload environment file").setInputFiles({
      name: ".env", mimeType: "text/plain",
      buffer: Buffer.from("APP_NAME=Citadel\nAPP_ENV=development\nAPP_VERSION=1.0.0\nAPI_URL=https://${API_HOST}\nLOG_LEVEL=${LOG_LEVEL}"),
    });
    await expect(environment.getByText("Missing", { exact: true })).toBeVisible();
    await expect(environment.locator(".file-variable").first()).toBeVisible();
    await capture("deployment-env-import", environment);

    const dialog = page.getByRole("dialog");
    await button("Add configuration file").click();
    await dialog.getByLabel("Filename").fill("settings.toml");
    await dialog.getByLabel("Container destination").fill("/etc/app/settings.toml");
    await button("Create file").click();
    const files = page.getByRole("group", { name: "Project files" }).locator("..");
    await files.locator(".view-lines").click();
    await page.keyboard.insertText('[api]\nhost = "${API_HOST}"\ntimeout = 30');
    await button("Link variable").click();
    await expect(files.locator(".file-variable").first()).toBeVisible();
    await capture("deployment-config-file", files);
  });
}
