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
        await form.getByRole('button', { name: 'Create credential' }).click();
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
          await page.getByRole('button', { name: 'Replace credential material' }).click();
          const dialog = page.getByRole('dialog');
          await expect(dialog.locator('[name=material]')).toHaveValue('');
          await dialog.locator('[name=material]').fill(randomUUID());
          await dialog.getByRole('button', { name: 'Replace credential material' }).click();
          await expect(dialog).toHaveCount(0);
          await expect(page.getByText(/Revision 2/)).toBeVisible();
          await page.goto('/credentials');
          await page.getByRole('searchbox', { name: 'Search resources by name' }).fill(name);
          await page.getByRole('combobox', { name: 'Usage' }).selectOption('Git');
          await page.getByRole('combobox', { name: 'Method' }).selectOption('Token');
          await page.getByRole('link', { name, exact: true }).click();
          await expect(page.getByText(/Revision 2/)).toBeVisible();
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
