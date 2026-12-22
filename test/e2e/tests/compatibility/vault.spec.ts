import { getAdminAccessToken } from '../../support/admin-api';
import { test, expect } from '../../support/test';

const providerPrefix = 'vault-e2e-';
const vaultAddress = process.env.CITADEL_E2E_VAULT_ADDRESS ?? 'http://vault:8200';
const vaultToken =
  process.env.CITADEL_E2E_VAULT_TOKEN ?? 'citadel-vault-acceptance-root-token';

test('Vault provider can be tested, saved, and edited without replacing its token', async ({
  page,
  request,
}) => {
  const providerName =
    `${providerPrefix}${Date.now()}-${Math.random().toString(16).slice(2, 10)}`;

  const headers = { Authorization: `Bearer ${await getAdminAccessToken(request)}` };
  const path = '/api/v1/credentials';
  let id: string | undefined;
  try {
    await page.goto('/credentials/add');
    await page.getByLabel('Name', { exact: true }).fill(providerName);
    await page.getByRole('combobox', { name: 'Resource type' }).click();
    await page.getByRole('option', { name: /Secret Provider/ }).click();
    await expect(page.getByRole('combobox', { name: 'Method' })).toContainText('Vault / OpenBao');
    await page.getByPlaceholder('https://vault.example.com').fill(vaultAddress);
    await expect(page.getByLabel('Mount path')).toHaveValue('secret');
    if (vaultAddress.startsWith('http:')) await page.getByRole('checkbox', { name: /without encryption/ }).check();
    await page.locator('[name=material]').fill(vaultToken);
    await page.getByRole('button', { name: 'Test connection' }).click();
    await expect(page.getByText('Token verified.', { exact: true })).toBeVisible();
    const saved = page.waitForResponse(r => r.url().endsWith(path) && r.request().method() === 'POST');
    await page.getByRole('button', { name: 'Create Credential', exact: true }).click();
    const result = await saved;
    expect(result.ok()).toBeTruthy();
    const body = await result.json();
    id = body.id;
    expect(id).toBeTruthy();
    expect(JSON.stringify(body).includes(vaultToken)).toBe(false);
    await page.getByRole('button', { name: providerName, exact: true }).click();
    const title = page.getByPlaceholder('Name', { exact: true });
    await title.fill(`${providerName}-edited`);
    await title.press('Enter');
    await expect(page.getByRole('button', { name: `${providerName}-edited` })).toBeVisible();
    await page.getByRole('button', { name: 'Test connection' }).click();
    await expect(page.getByText('Token verified using the stored token.', { exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'Replace credential material' }).click();
    await expect(page.getByRole('dialog').locator('[name=material]')).toHaveValue('');
  } finally {
    if (id) expect((await request.delete(path, { headers, data: { ids: [id] } })).ok()).toBeTruthy();
  }
});

for (const provider of ['Infisical', 'Doppler'] as const) {
  test(provider + ' can be saved offline and retains its scope without exposing login fields', async ({
    page,
    request,
  }) => {
    const headers = { Authorization: 'Bearer ' + await getAdminAccessToken(request) };
    const path = '/api/v1/credentials';
    const name = provider.toLowerCase() + '-' + Date.now();
    const infisical = provider === 'Infisical';
    let id: string | undefined;
    try {
      await page.goto('/credentials/add');
      await page.getByLabel('Name', { exact: true }).fill(name);
      await page.getByRole('combobox', { name: 'Resource type' }).click();
      await page.getByRole('option', { name: /Secret Provider/ }).click();
      await page.getByRole('combobox', { name: 'Method' }).click();
      await page.getByRole('option', { name: provider }).click();
      if (infisical) {
        await page.getByPlaceholder('https://app.infisical.com').fill('https://offline.invalid/proxy');
        await page.getByLabel('Client ID', { exact: true }).fill('fixture-identity');
      }
      await page.getByLabel(infisical ? 'Project ID' : 'Project', { exact: true }).fill('payments');
      await page.getByLabel(infisical ? 'Environment slug' : 'Config', { exact: true }).fill('prod');
      await page.locator('[name=material]').fill(infisical ? 'fixture-secret' : 'dp.st.prod.fixture-secret');
      const saved = page.waitForResponse(r => r.url().endsWith(path) && r.request().method() === 'POST');
      await page.getByRole('button', { name: 'Create Credential', exact: true }).click();
      const response = await saved;
      expect(response.ok()).toBeTruthy();
      const body = await response.json();
      id = body.id;
      expect(body.method).toBe(provider);
      expect(body.project).toBe('payments');
      expect(infisical ? body.environment : body.config).toBe('prod');
      expect(JSON.stringify(body)).not.toMatch(/fixture-identity|fixture-secret/);
      await page.getByRole('button', { name: 'Replace credential material' }).click();
      await expect(page.getByRole('dialog').locator('[name=material]')).toHaveValue('');
      if (infisical) await expect(page.getByRole('dialog').locator('[name=login]')).toHaveValue('');
    } finally {
      if (id) expect((await request.delete(path, { headers, data: { ids: [id] } })).ok()).toBeTruthy();
    }
  });
}
