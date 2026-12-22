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

test('form navigation keeps the chosen section during a jump and reveals it when Advanced reopens', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 940 });
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await page.goto('/stacks/add');
  await page.getByRole('combobox', { name: 'Stack Source' }).click();
  await page.getByRole('option', { name: /Web Editor/ }).click();
  const nav = page.getByRole('navigation', { name: 'Form sections' });
  const target = nav.getByRole('link', { name: 'Pre Deploy' });
  await expect(target).toBeVisible();
  const selected = await nav.evaluate((list) => new Promise<string[]>((resolve) => {
    const root = document.querySelector('#main-scroll-container')!;
    const changes: string[] = [];
    const observer = new MutationObserver(() => {
      changes.push(list.querySelector('[aria-current="location"]')?.textContent ?? '');
    });
    observer.observe(list, { subtree: true, attributeFilter: ['aria-current'] });
    root.addEventListener('scrollend', () => {
      observer.disconnect();
      resolve(changes);
    }, { once: true });
    list.querySelector<HTMLAnchorElement>('a[aria-label="Pre Deploy"]')!.click();
  }));
  expect(selected).toEqual(['Pre Deploy']);
  await expect(target).toHaveAttribute('aria-current', 'location');

  await page.setViewportSize({ width: 1440, height: 530 });
  await nav.getByText('Advanced').click();
  await expect(target).toBeHidden();
  await page.locator('#main-scroll-container').evaluate((root) => { root.scrollTop = root.scrollHeight; });
  const last = nav.getByRole('link', { name: 'Destroy' });
  await expect(last).toHaveAttribute('aria-current', 'location');
  await expect(last).toBeInViewport({ ratio: 1 });
});

test('resource forms use the same Compact, Wide and Full widths as the resource list', async ({ page }) => {
  await page.setViewportSize({ width: 2160, height: 1100 });
  const widths = () => page.locator('.app-content').evaluate((content) => {
    const root = document.documentElement;
    const original = root.dataset.contentLayout;
    const result = ['compact', 'wide', 'full'].map((layout) => {
      root.dataset.contentLayout = layout;
      return content.clientWidth;
    });
    if (original === undefined) delete root.dataset.contentLayout;
    else root.dataset.contentLayout = original;
    return result;
  });

  await page.goto('/stacks');
  await expect(page.getByRole('heading', { name: 'Stacks', exact: true })).toBeVisible();
  const list = await widths();
  expect(list[0]).toBeLessThan(list[1]);
  expect(list[1]).toBeLessThan(list[2]);
  await page.goto('/stacks/add');
  await expect(page.getByRole('combobox', { name: 'Stack Source' })).toBeVisible();
  expect(await widths()).toEqual(list);
});

test('workload forms start with a dedicated Platform section before Details', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  for (const resource of ['deployments', 'stacks', 'swarm-services']) {
    await page.goto(`/${resource}/add`);
    const form = page.locator('main.flat-form-controls');
    const platform = form.getByRole('combobox', { name: 'Platform', exact: true });
    const name = form.getByRole('textbox', { name: 'Name', exact: true });
    const links = page.getByRole('navigation', { name: 'Form sections' }).getByRole('link');
    await expect(links.first()).toHaveText('Platform');
    await expect(links.nth(1)).toHaveText('Details');
    await expect(form.locator('#platformId')).toContainText('Platform');
    await expect(form.locator('#details')).toContainText('Name');
    const platformBottom = await platform.evaluate((el) => el.getBoundingClientRect().bottom);
    expect(await name.evaluate((el) => el.getBoundingClientRect().top)).toBeGreaterThan(platformBottom);
  }
});

test('Stack controls stay aligned with their labels when a build binding is added', async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 1100 });
  await page.goto('/stacks/add');
  await page.getByRole('combobox', { name: 'Stack Source' }).click();
  await page.getByRole('option', { name: /Web Editor/ }).click();

  const form = page.locator('main.flat-form-controls');
  const add = form.getByRole('button', { name: 'Add Service Binding' });
  await expect(add).toBeVisible();
  const left = (field: typeof add) => field.evaluate((el) => el.getBoundingClientRect().left);
  const start = await left(form.getByRole('heading', { name: 'Container Registry' }));
  for (const field of [
    form.getByRole('combobox', { name: 'Container Registry' }),
    add,
    form.getByRole('combobox', { name: 'Auto Update' }),
    form.getByRole('textbox', { name: 'Generated env file path' }),
    form.getByRole('textbox', { name: 'Project name' }),
    form.getByRole('combobox', { name: 'Mode', exact: true }),
  ]) {
    expect(await left(field)).toBeCloseTo(start, 0);
  }
  const checkSwitchLayout = async () => {
    for (const name of ['Alert on drift', 'Mark degraded']) {
      const label = form.getByText(name, { exact: true });
      const toggle = form.getByRole('switch', { name });
      expect(await left(toggle)).toBeCloseTo(await left(label), 0);
      const above = name === 'Mark degraded' ? form.getByText('Also record the change in Activities.') : label;
      const bottom = await above.evaluate((el) => el.getBoundingClientRect().bottom);
      expect(await toggle.evaluate((el) => el.getBoundingClientRect().top)).toBeGreaterThan(bottom);
    }
  };
  await checkSwitchLayout();

  await add.click();
  const service = form.getByRole('textbox', { name: 'Compose service' });
  await service.fill('api');
  expect(await left(add)).toBeCloseTo(start, 0);
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(service).toHaveValue('api');
  expect(await left(add)).toBeCloseTo(await left(service), 0);
  await checkSwitchLayout();
});

test('deployment image choices lead to their settings and only related fields share a row', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/deployments/add');
  const source = page.getByRole('radiogroup', { name: 'Image Source' });
  await source.getByRole('radio', { name: 'Local' }).click();
  const local = page.getByRole('combobox', { name: 'Local Image' });
  await expect(local).toBeVisible();

  const top = (field: typeof source) => field.evaluate((el) => el.getBoundingClientRect().top);
  const left = (field: typeof source) => field.evaluate((el) => el.getBoundingClientRect().left);
  expect(await top(local)).toBeGreaterThan(await top(source));
  expect(await left(local)).toBeCloseTo(await left(source), 0);
  await source.getByRole('radio', { name: 'Build' }).click();
  const build = page.getByRole('combobox', { name: 'Build', exact: true });
  await expect(build).toBeVisible();
  expect(await top(build)).toBeGreaterThan(await top(source));
  expect(await left(build)).toBeCloseTo(await left(source), 0);
  await source.getByRole('radio', { name: 'Local' }).click();

  // Constrain the form independently of the desktop viewport.
  await page.locator('main.flat-form-controls').evaluate((el) => { el.style.maxWidth = '600px'; });
  expect(await top(local)).toBeGreaterThan(await top(source));
  await expect(source.getByRole('radio', { name: 'Local' })).toBeChecked();

  await page.locator('main.flat-form-controls').evaluate((el) => { el.style.maxWidth = '210px'; });
  const fallback = page.getByRole('combobox', { name: 'Image Source' });
  await expect(fallback).toHaveText(/Local/);
  await fallback.click();
  await page.getByRole('option', { name: /^External/ }).click();
  await page.locator('main.flat-form-controls').evaluate((el) => { el.style.maxWidth = ''; });
  await expect(source.getByRole('radio', { name: 'External' })).toBeChecked();
  await expect(local).toHaveCount(0);
  const registry = page.getByRole('combobox', { name: 'Container Registry' });
  const reference = page.getByRole('textbox', { name: 'Image Reference' });
  await expect(registry).toBeVisible();
  await expect(reference).toBeVisible();
  expect(await top(reference)).toBeCloseTo(await top(registry), 0);
  await page.setViewportSize({ width: 390, height: 844 });
  expect(await top(reference)).toBeGreaterThan(await top(registry));
});

test('Swarm scheduling and added ports and mounts adapt to narrow forms', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/swarm-services/add');
  const mode = page.getByRole('radiogroup', { name: 'Mode', exact: true });
  const replicas = page.getByRole('spinbutton', { name: 'Replicas' });
  await expect(replicas).toBeVisible();
  const top = (field: typeof mode) => field.evaluate((el) => el.getBoundingClientRect().top);
  expect(await top(replicas)).toBeGreaterThan(await top(mode));
  await page.getByRole('button', { name: 'Increase Replicas' }).click();
  await expect(replicas).toHaveValue('2');
  await mode.getByRole('radio', { name: 'Global' }).click();
  await expect(replicas).toHaveCount(0);

  await page.getByRole('button', { name: 'Add port' }).click();
  await page.getByRole('button', { name: 'Add mount' }).click();
  const port = page.getByLabel('Published port 1');
  const source = page.getByLabel('Mount source 1');
  await port.fill('8080');
  await source.fill('data');
  await page.setViewportSize({ width: 320, height: 800 });
  for (const field of [port, source, page.getByLabel('Target port 1'), page.getByLabel('Mount target 1')]) {
    expect(await field.evaluate((el) => el.clientWidth)).toBeGreaterThan(100);
  }
  const root = page.locator('#main-scroll-container');
  expect(await root.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
  await expect(port).toHaveValue('8080');
  await expect(source).toHaveValue('data');
});

test('backup repository settings reflow without losing the selected S3 destination', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/backup-repositories/add');
  const type = page.getByRole('radiogroup', { name: 'Type', exact: true });
  await type.getByRole('radio', { name: 'S3-compatible' }).click();

  const bucket = page.getByRole('textbox', { name: 'Bucket', exact: true });
  const prefix = page.getByRole('textbox', { name: 'Prefix', exact: true });
  await bucket.fill('e2e-bucket');
  await prefix.fill('daily');
  const top = (field: typeof bucket) => field.evaluate((el) => el.getBoundingClientRect().top);
  expect(await top(prefix)).toBeGreaterThan(await top(bucket));

  await page.setViewportSize({ width: 390, height: 844 });
  expect(await top(prefix)).toBeGreaterThan(await top(bucket));
  await expect(bucket).toHaveValue('e2e-bucket');
  await expect(prefix).toHaveValue('daily');

  await type.getByRole('radio', { name: 'Filesystem' }).click();
  await expect(bucket).toHaveCount(0);
  await expect(page.getByRole('textbox', { name: 'Repository Path' })).toBeVisible();
});
