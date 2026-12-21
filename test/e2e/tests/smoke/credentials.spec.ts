import { randomUUID } from 'node:crypto';
import { getAdminAccessToken } from '../../support/admin-api';
import { test, expect } from '../../support/test';

test.use({ trace: 'off', screenshot: 'off', video: 'off' });

test.describe('Credentials', () => {
  test('an open Git form drops a credential deleted by another client', async ({ page, request }) => {
    const name = `e2e-${randomUUID()}`;
    const headers = { Authorization: `Bearer ${await getAdminAccessToken(request)}` };
    const path = '/api/v1/credentials';
    const destination = 'https://git.example.test';
    const created = await request.post(path, {
      headers,
      data: { name, method: 'Token', destination, material: { secret: randomUUID() } },
    });
    expect(created.ok()).toBeTruthy();
    const { id } = await created.json();
    let deleted = false;
    try {
      await page.goto('/git-repos/add');
      await page.getByPlaceholder('e.g. https://github.com/org/repo').fill(`${destination}/team/app`);
      const picker = page.getByLabel('Credential', { exact: true });
      await picker.click();
      await page.getByText(name, { exact: false }).click();
      await expect(picker).toContainText(name);
      deleted = (await request.delete(path, { headers, data: { ids: [id] } })).ok();
      expect(deleted).toBeTruthy();
      await expect(page.getByText(/This selection is unavailable/)).toBeVisible();
      await expect(picker).not.toContainText(name);
    } finally {
      if (!deleted) await request.delete(path, { headers, data: { ids: [id] } });
    }
  });

  for (const source of ['credentials', 'git-repos', 'registries'] as const) {
    test(`create a login from ${source} without retaining its secret`, async ({ page, request }) => {
      const name = `e2e-${randomUUID()}`;
      const secret = randomUUID();
      const headers = { Authorization: `Bearer ${await getAdminAccessToken(request)}` };
      const path = '/api/v1/credentials';
      let id: string | undefined;
      try {
        await page.goto(`/${source}/add`);
        if (source === 'git-repos') {
          await page.getByPlaceholder('e.g. https://github.com/org/repo').fill('https://git.example.test/team/app');
        } else if (source === 'registries') {
          await page.getByRole('combobox', { name: 'Provider' }).click();
          await page.getByRole('option', { name: /Custom/ }).click();
          await page.getByPlaceholder('registry.example.com:5000').fill('registry.example.test');
        }
        const inline = source !== 'credentials';
        if (inline) await page.getByRole('button', { name: 'Create credential' }).click();
        const form = inline ? page.getByRole('dialog') : page;
        if (!inline) await form.getByLabel('Destination', { exact: true }).fill('https://git.example.test');
        await form.getByLabel('Name', { exact: true }).fill(name);
        if (source === 'registries') await form.getByLabel('Login username').fill('fixture');
        await form.locator('[name=material]').fill(secret);
        const saved = page.waitForResponse(r => r.url().endsWith(path) && r.request().method() === 'POST');
        await form.getByRole('button', { name: inline ? 'Create credential' : 'Create Credential', exact: true }).click();
        const result = await saved;
        expect(result.ok()).toBeTruthy();
        const value = await result.json();
        id = value.id;
        expect(id).toBeTruthy();
        expect(JSON.stringify(value).includes(secret)).toBe(false);
        if (inline) {
          await expect(page.getByRole('dialog')).toHaveCount(0);
          await expect(page.getByLabel('Credential', { exact: true })).toContainText(name);
          await expect(page).toHaveURL(new RegExp(`/${source}/add`));
        } else {
          await expect(page).toHaveURL(new RegExp(`/credentials/edit/${id}`));
          await expect(page.getByRole('tab', { name: 'Config', exact: true })).toHaveAttribute('aria-selected', 'true');
          await expect(page.getByRole('tablist', { name: 'Resource sections' }).getByRole('tab')).toHaveText([
            'Config', 'Activities',
          ]);
          await page.getByRole('button', { name: 'Replace credential material' }).click();
          const dialog = page.getByRole('dialog');
          await expect(dialog.locator('[name=material]')).toHaveValue('');
          await dialog.locator('[name=material]').fill(randomUUID());
          await dialog.getByRole('button', { name: 'Replace credential material' }).click();
          await expect(dialog).toHaveCount(0);
          await expect(page.getByText(/Revision 2/)).toBeVisible();
          await page.goto('/credentials');
          await page.getByRole('searchbox', { name: 'Search resources by name' }).fill(name);
          for (const [label, option] of [['Resource type', 'Git Repository'], ['Method', 'Access token']]) {
            await page.getByRole('button', { name: `${label} filter`, exact: true }).click();
            await page.getByRole('option', { name: option, exact: true }).click();
            await page.keyboard.press('Escape');
            const removeLabel = `Remove ${option} ${label.toLowerCase()} filter`;
            await expect(page.getByRole('button', { name: removeLabel })).toBeVisible();
          }
          await page.getByRole('link', { name, exact: true }).click();
          await expect(page.getByText(/Revision 2/)).toBeVisible();
          await expect(page.locator('[name=material]')).toHaveCount(0);
          await expect(page.getByText('Credential details', { exact: true })).toHaveCount(0);
          await expect(page.getByRole('button', { name: 'Save', exact: true })).toHaveCount(0);
          await page.getByRole('button', { name, exact: true }).click();
          const renamed = page.waitForResponse(
            r => r.url().endsWith(`${path}/${id}`) && r.request().method() === 'PATCH',
          );
          const title = page.getByPlaceholder('Name', { exact: true });
          await title.fill(`${name}-edited`);
          await title.press('Enter');
          const rename = await renamed;
          expect(rename.ok()).toBeTruthy();
          expect(rename.request().postDataJSON()).toEqual({ name: `${name}-edited`, rowVersion: expect.any(Number) });
          await expect(page.getByRole('button', { name: `${name}-edited` })).toBeVisible();
          await page.getByRole('button', { name: 'Edit description' }).click();
          await page.getByLabel('Description', { exact: true }).fill('Build pipeline');
          const patched = page.waitForResponse(
            r => r.url().endsWith(`${path}/${id}`) && r.request().method() === 'PATCH',
          );
          await page.getByRole('button', { name: 'Save', exact: true }).click();
          const response = await patched;
          expect(response.ok()).toBeTruthy();
          expect(response.request().postDataJSON()).toEqual({
            description: 'Build pipeline', rowVersion: (await rename.json()).rowVersion,
          });
          await page.reload();
          await expect(page.getByText('Build pipeline', { exact: true }).first()).toBeVisible();
        }
        const cached = await page.evaluate(() => JSON.stringify([localStorage, sessionStorage]));
        expect(cached.includes(secret)).toBe(false);
      } finally {
        if (id) {
          const deleted = await request.delete(path, { headers, data: { ids: [id] } });
          expect(deleted.ok()).toBeTruthy();
        }
      }
    });
  }
});
