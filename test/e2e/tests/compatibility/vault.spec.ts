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
    await expect(page.getByRole('combobox', { name: 'Method' })).toHaveCount(0);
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
