import type { Page } from '@playwright/test';

import { getAdminAccessToken } from '../../support/admin-api';
import { getRuntimeContainer, runInDockerDaemon } from '../../support/docker';
import {
  cleanupRuntimeFixture,
  createRuntimeDeployment,
  createRuntimeFixture,
  getRuntimeStack,
  updateRuntimeStack,
} from '../../support/runtime-api';
import { expect, test } from '../../support/test';

const pending = /motion-safe:animate-pending-action/;
const redeploy = (page: Page) => page.getByRole('button', { name: 'Redeploy', exact: true });

async function retrySavedChanges(page: Page, name: string) {
  await expect(redeploy(page)).toHaveClass(pending);
  await page.reload();
  await expect(redeploy(page)).toHaveClass(pending);
  await redeploy(page).click();
  const dialog = page.getByRole('dialog', { name: 'Confirm Redeploy' });
  await dialog.getByLabel(`Enter ${name} to confirm`).fill(name);
  await dialog.getByRole('button', { name: 'Redeploy', exact: true }).click();
  // Wait for the confirmation's exit animation and focus restoration.
  await expect(page.locator('[data-slot="dialog-content"]')).toHaveCount(0);
  await expect(page.getByRole('dialog', { name: /^(Deploy|Stack)$/ })).toBeFocused();
  await expect(page.locator('[data-slot="tooltip-content"]:visible')).toHaveCount(0);
}

test('a failed first deployment can be renamed and retried without replacing the name owner', async ({
  page,
  request,
}) => {
  test.setTimeout(240_000);
  const headers = { Authorization: `Bearer ${await getAdminAccessToken(request)}` };
  const fixture = await createRuntimeFixture(request);
  const name = `${fixture.name}-occupied`;
  const renamed = `${fixture.name}-renamed`;
  let id: string | undefined;
  let owner: string | undefined;
  try {
    id = await createRuntimeDeployment(request, fixture, name);
    owner = await runInDockerDaemon('run', '-d', '--name', name, 'busybox:1.36.1', 'sleep', '1200');
    const failed = await request.post('/api/v1/deployments/apply', {
      headers,
      data: { id, recreate: false },
      timeout: 120_000,
    });
    expect(failed.ok()).toBeTruthy();
    await page.goto(`/deployments/edit/${id}`);
    await expect(page.getByText(/A container already uses this name/)).toBeVisible();
    await expect(page.getByText('Container missing', { exact: true })).toHaveCount(0);
    await page.getByRole('button', { name, exact: true }).click();
    const title = page.getByPlaceholder('Name', { exact: true });
    await title.fill(renamed);
    const saved = page.waitForResponse(
      (r) => r.request().method() === 'POST' && new URL(r.url()).pathname === '/api/v1/deployments/rename',
    );
    await title.press('Enter');
    expect((await saved).ok()).toBeTruthy();
    await expect(page.getByRole('button', { name: renamed, exact: true })).toBeVisible();
    await expect(page.getByText('Container missing', { exact: true })).toHaveCount(0);
    await retrySavedChanges(page, renamed);
    await expect.poll(async () => {
      const response = await request.get(`/api/v1/deployments/${id}`, { headers });
      return (await response.json()).status;
    }, { timeout: 90_000 }).toBe('Healthy');
    await page.reload();
    await expect(redeploy(page)).toBeEnabled();
    await expect(redeploy(page)).not.toHaveClass(pending);
    await expect(page.getByText(/A container already uses this name/)).toHaveCount(0);
    expect(await runInDockerDaemon('inspect', '--format', '{{.State.Running}}', renamed)).toBe('true');
    expect(await runInDockerDaemon('inspect', '--format', '{{.Id}} {{.State.Running}}', name)).toBe(`${owner} true`);
  } finally {
    if (owner) await runInDockerDaemon('rm', '-f', owner);
    if (id) {
      const removed = await request.delete('/api/v1/deployments', { headers, data: [id] });
      expect(removed.ok()).toBeTruthy();
    }
    await cleanupRuntimeFixture(request, fixture);
  }
});

test('a failed first stack apply prompts for redeploy after the configuration is fixed', async ({
  page,
  request,
}) => {
  test.setTimeout(240_000);
  const headers = { Authorization: `Bearer ${await getAdminAccessToken(request)}` };
  const fixture = await createRuntimeFixture(request);
  const { stackId } = fixture;
  try {
    const stack = await getRuntimeStack(request, stackId);
    const changed = await request.patch(`/api/v1/stacks/${stackId}`, {
      headers,
      data: {
        spec: {
          ...stack.spec,
          composeFile: `services:
  runtime:
    image: busybox:1.36.1
    entrypoint: ["/missing-fixture-executable"]
`,
        },
      },
    });
    expect(changed.ok()).toBeTruthy();
    const failed = await request.post('/api/v1/stacks/apply', {
      headers,
      data: { id: stackId, recreate: false },
      timeout: 120_000,
    });
    expect(failed.ok()).toBeTruthy();
    expect((await getRuntimeStack(request, stackId)).status).toBe('Failed');
    await page.goto(`/stacks/edit/${stackId}`);
    await expect(redeploy(page)).toBeEnabled();
    await updateRuntimeStack(request, fixture, 'two');
    await retrySavedChanges(page, fixture.name);
    await expect.poll(async () => (await getRuntimeStack(request, stackId)).status, {
      timeout: 90_000,
    }).toBe('Healthy');
    await page.reload();
    await expect(redeploy(page)).toBeEnabled();
    await expect(redeploy(page)).not.toHaveClass(pending);
    const container = await getRuntimeContainer(stackId);
    expect(container.running).toBeTruthy();
    expect(container.labels['citadel.e2e.release']).toBe('two');
  } finally {
    await cleanupRuntimeFixture(request, fixture);
  }
});
