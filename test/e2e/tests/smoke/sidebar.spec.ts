import { test, expect } from '../../support/test';

test('sidebar navigation reaches resource pages and nested configuration', async ({ page }) => {
  await page.goto('/');

  await page.getByRole('link', { name: 'Stacks' }).click();
  await expect(page).toHaveURL(/\/stacks$/);
  await expect(page.getByRole('heading', { name: 'Stacks', level: 1 })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Add Stack', exact: true }).first()).toBeVisible();

  await page.getByRole('button', { name: 'Configuration' }).click();
  await page.getByRole('menuitem', { name: 'Tags' }).click();
  await expect(page).toHaveURL(/\/tags$/);
  await expect(page.getByRole('button', { name: 'Add Tag' })).toBeVisible();
});
