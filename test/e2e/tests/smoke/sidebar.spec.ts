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

test('form actions follow the sections and the sidebar stays put at the end of the page', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto('/deployments/add');
  const sections = page.getByRole('navigation', { name: 'Form sections' });
  const last = sections.getByRole('link').last();
  await expect(last).toBeVisible();

  const root = page.locator('#main-scroll-container');
  await root.evaluate((el) => { el.scrollTop = el.scrollHeight - el.clientHeight - 100; });
  const before = await sections.evaluate((el) => el.getBoundingClientRect().top);
  await root.evaluate((el) => { el.scrollTop = el.scrollHeight; });
  await expect(last).toHaveAttribute('aria-current', 'location');
  expect(await sections.evaluate((el) => el.getBoundingClientRect().top)).toBeCloseTo(before, 0);

  const create = page.getByRole('button', { name: 'Create Deployment', exact: true });
  await expect(create).toBeInViewport();
  const gap = await create.evaluate((el) => el.getBoundingClientRect().top)
    - await last.evaluate((el) => el.getBoundingClientRect().bottom);
  expect(gap).toBeGreaterThanOrEqual(0);
  expect(gap).toBeLessThan(40);
});
