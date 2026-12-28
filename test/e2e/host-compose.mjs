// Only called by the isolated guest runner. Refuse an arbitrary application URL,
// inherited credentials, screenshots and recorded browser state.
import { readFile } from 'node:fs/promises';
import { chromium, expect } from '@playwright/test';

const [platform, secret, port] = process.argv.slice(2);
if (!['LocalGuest', 'DirectGuest', 'EdgeGuest'].includes(platform) || !/^\d{5}$/.test(port) || !secret) {
  throw new Error('Blocked — use the disposable Host browser runner');
}
const scheme = platform === 'LocalGuest' ? 'http' : 'https';
const browser = await chromium.launch();
const open = async () => {
  const view = await browser.newPage({ baseURL: scheme + '://127.0.0.1:' + port, viewport: { width: 1360, height: 900 } });
  view.setDefaultTimeout(30000);
  return view;
};
const page = await open();
const login = async (target, reader = false) => {
  await target.goto('/stacks');
  await target.getByLabel('Email address or username').fill(reader ? 'reader@example.test' : 'admin@example.test');
  await target.getByLabel('Password', { exact: true }).fill((await readFile(reader ? secret.replace(/browser-password$/, 'browser-reader') : secret, 'utf8')).trim());
  await target.getByRole('button', { name: 'Sign in', exact: true }).click();
};
const edit = async (target, value) => {
  await target.bringToFront();
  const line = target.locator('.view-line').filter({ hasText: 'REV:' }).first();
  await line.click();
  await target.keyboard.press('End');
  await target.keyboard.press('Control+Shift+ArrowLeft');
  await target.keyboard.insertText(value);
  await expect(line).toContainText('REV: ' + value);
};
const button = name => page.getByRole('button', { name, exact: true });
const select = name => page.getByText(name, { exact: true }).first().click();
const click = name => button(name).click();
const visible = text => expect(page.getByText(text, { exact: true }).first()).toBeVisible({timeout:15000});
const tab = name => page.getByRole('tab', { name, exact: true }).click();
const acknowledge = async () => {
  const box = page.getByRole('checkbox', {name: /I reviewed these effects/});
  await expect(box).not.toBeChecked();
  await box.check();
};
const approve = async (label, action) => {
  await click('Review changes');
  await click(label);
  const path = action === 'Deployment' ? 'deployment-authorization' : 'ownership';
  await button('Confirm ' + action).waitFor();
  const submitted = page.waitForResponse(r => r.url().endsWith('/host-source/' + path)
    && r.request().method() === 'PUT' && r.request().postDataJSON().acknowledge === true);
  await click('Confirm ' + action);
  expect((await submitted).status()).toBe(200);
};
const deploy = async (version) => {
  await click('Review deployment');
  await acknowledge();
  await click('Confirm deployment');
  await visible('Confirmed release v' + version);
};
const services = async () => {
  await tab('Services');
  await visible('family_photos-web-1');
  await visible('family_photos-worker-1');
  const view = page.getByRole('combobox', { name: 'Stack view' });
  await view.click();
  await page.getByRole('option', {name:'Logs',exact:true}).click();
  await expect(view).toHaveText('Logs');
  const log = page.getByText('verified-guest-log-web', {exact:false}).first();
  await expect(log).toBeVisible({timeout:20000});
  await view.click();
  await page.getByRole('option', {name:'Terminal',exact:true}).click();
  await page.getByRole('combobox').filter({ hasText: 'bash' }).click();
  await page.getByRole('option', {name:'sh',exact:true}).click();
  await click('Connect');
  await expect(button('Disconnect')).toBeVisible({timeout:15000});
  const input = page.locator('.xterm-helper-textarea');
  // Command echo alone cannot prove that the correct shell ran.
  await input.fill('echo verified-terminal-$((13+29))');
  await input.press('Enter');
  await expect(page.locator('.xterm-rows')).toContainText('verified-terminal-42',{timeout:15000});
  await click('Disconnect');
  await view.click();
  await page.getByRole('option', {name:'Logs',exact:true}).click();
  await expect(log).toBeVisible({timeout:20000});
};
const choose = async () => {
  await select('Select a value...');
  await select('Host files');
  await click('Browse shared directories');
  await click('Find projects');
  await select('photos');
};
const fit = async () => {
  expect(await page.evaluate(() => document.body.scrollWidth <= window.innerWidth)).toBe(true);
};
try {
  await login(page);
  await visible('No stacks yet');
  await button('Add Stack').first().click();
  await select('Select Platform');
  await select(platform);
  await choose();
  await page.getByPlaceholder('stack-name').fill('family_photos');
  await page.getByPlaceholder('family_photos').fill('family_photos');
  await click('Review selection');
  await visible('Ready to link');
  await click('Link Stack');
  await visible('Linked · No Citadel deployment yet');
  await expect(button('Review deployment')).toHaveCount(0);
  await approve('Review deployment approval', 'Deployment');
  await deploy(2);
  await visible('2 pending container reviews');
  await approve('Review current IDs', 'Admit');
  await services();
  console.log('Browser link, separate approval and actual services passed');
  await tab('Config');
  await click('Open selected Compose documents');
  await click('Open compose.yaml');
  // Two independent sessions review different changes from the same
  // revision. Neither stale evidence nor the revoked session may save.
  const second = await open();
  const other = name => second.getByRole('button', { name, exact: true });
  await login(second);
  await second.getByText('family_photos', {exact:true}).first().waitFor();
  await second.goto(page.url());
  await other('Open selected Compose documents').click();
  await other('Open compose.yaml').click();
  await edit(second, 'stale');
  await other('Review save').click();
  await other('Confirm save').waitFor();
  await edit(page,'two');
  await click('Review save');
  await click('Confirm save');
  await visible('Changed');
  const saveResponse = () => second.waitForResponse(response => response.url().endsWith('/host-source/file') && response.request().method()==='PUT');
  const stale = saveResponse();
  await second.bringToFront();
  await other('Confirm save').click();
  expect((await stale).status()).toBe(409);
  await second.getByText(/Your draft is still here/).waitFor();
  await other('Compare with disk').click();
  await other('Keep draft and review again').click();
  await expect(second.locator('.view-line').filter({ hasText: 'REV: stale' }).first()).toBeVisible();
  await other('Review save').click();
  await other('Confirm save').waitFor();
  expect(await second.evaluate(async()=> (await fetch('/api/v1/authentication/logout',{method:'POST'})).status)).toBe(204);
  const revoked=saveResponse();
  await other('Confirm save').click();
  expect([401,403]).toContain((await revoked).status());
  await expect(second.locator('.view-line').filter({hasText:'REV: stale'})).toHaveCount(0);
  await second.close();
  console.log('Browser stale review, retained draft, compare and revoked session passed');
  await deploy(3);
  await visible('1 pending container reviews');
  // Only Stack rights. The replacement reuses the display name but has
  // no Stack access. Wait for worker evidence before each negative check.
  const reader = await open();
  await login(reader, true);
  await reader.getByText('family_photos', {exact:true}).first().waitFor();
  await reader.goto(page.url());
  await reader.getByRole('tab', {name:'Services', exact:true}).click();
  const workerName = reader.getByText('family_photos-worker-1', {exact:true}).first();
  const webNames = reader.getByText('family_photos-web-1', {exact:true});
  await expect(workerName).toBeVisible();
  await expect(webNames).toHaveCount(0);
  const stackView = reader.getByRole('combobox', {name:'Stack view'});
  if ((await stackView.textContent()) !== 'Logs') {
    await stackView.click();
    await reader.getByRole('option', {name:'Logs',exact:true}).click();
  }
  await expect(reader.getByText('verified-guest-log-worker', {exact:false}).first()).toBeVisible({timeout:20000});
  await expect(reader.getByText('verified-guest-log-web', {exact:false})).toHaveCount(0);
  await stackView.click();
  await reader.getByRole('option', {name:'Terminal',exact:true}).click();
  await expect(workerName).toBeVisible();
  await expect(webNames).toHaveCount(0);
  await reader.getByRole('combobox').filter({ hasText: 'bash' }).click();
  await reader.getByRole('option', {name:'sh',exact:true}).click();
  await reader.getByRole('button', {name:'Connect',exact:true}).click();
  await expect(reader.getByRole('button', {name:'Disconnect',exact:true})).toBeVisible({timeout:15000});
  await reader.close();
  await page.bringToFront();
  console.log('Browser held same-name replacement and discarded old logs while worker remained accessible passed');
  await tab('Config');
  await approve('Review current IDs', 'Admit');
  await page.setViewportSize({ width: 390, height: 844 });
  await tab('Releases');
  await click('Review rollback');
  const dialog = page.getByRole('dialog',{name:'Restore the selected release'});
  await expect(dialog).toBeVisible();
  expect(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
  await fit();
  await acknowledge();
  await click('Confirm rollback');
  await visible('v4');
  await tab('Config');
  await click('Review changes');
  await visible('Last manual review');
  await visible('Changed');
  await fit();
  await click('Stop managing');
  await page.getByLabel('Type the exact Compose project name').fill('family_photos');
  const removal = page.waitForResponse(r => r.url().endsWith('/unmanage') && r.request().method() === 'POST');
  await click('Remove link');
  const removed = await removal;
  expect(removed.status()).toBe(204);
  await visible('No stacks yet');
  console.log('Browser save, update, mobile rollback and stop managing passed');
  await page.setViewportSize({ width: 1360, height: 900 });
  await button('Add Stack').first().click();
  await select('Select Platform');
  await select(platform);
  await choose();
  await page.getByPlaceholder('stack-name').fill('family_photos');
  await page.getByPlaceholder('family_photos').fill('family_photos');
  await click('Review selection');
  await click('Import Stack');
  await expect(page.getByLabel('Compose project name')).toHaveValue('family_photos');
  await click('Use selection');
  await expect(button('Import Project')).toBeEnabled();
  console.log('Browser occupied Add Stack preserved the Host selection and offered import passed');
  await page.goto('/platforms');
  await page.getByRole('link', { name: platform, exact: true }).click();
  await expect(page).toHaveURL(/\/platforms\/edit\/[0-9a-f-]{36}(?:#.*)?$/);
  // Use the independent Platform permission after detaching. Import must
  // leave the stopped worker and the running web container exactly as found.
  const platformPath = '/api/v1/platforms/' + new URL(page.url()).pathname.split('/').pop();
  const inventoryPath = platformPath + '/containers';
  // Only the guest origin may receive the short-lived test session. Keep
  // request headers out of assertion failures and refuse all redirects.
  const authorization = await removed.request().headerValue('authorization');
  if (!authorization) throw new Error('Expected authenticated removal');
  const guestRequest = async (method, path, options = {}) => {
    if (!path.startsWith('/api/v1/')) throw new Error('Expected a local guest API path');
    try {
      return await page.request.fetch(path, {
        method, data: options.data, maxRedirects: 0,
        headers: options.origin ? { authorization, Origin: options.origin } : { authorization },
      });
    } catch (error) {
      // Playwright's call log can contain credentials. Expose the operation
      // and transport error code without the original request headers.
      throw new Error(`Guest ${method} failed (${error.code ?? 'transport error'})`);
    }
  };
  // Exercise the HTTP origin guard with the same valid session. The
  // request always goes to the guest, even for the untrusted Origin.
  const guestOrigin = scheme + '://127.0.0.1:' + port;
  const roots = platformPath + '/host-stack-roots';
  const allowed = await guestRequest('GET', roots, {origin: guestOrigin});
  expect(allowed.status()).toBe(200);
  const hostSource = new URL(removed.url()).pathname.replace(/unmanage$/, 'host-source');
  for (const [method, path, data] of [
    ['GET', roots],
    ['POST', platformPath + '/unmanaged-compose-projects/family_photos/import-draft'],
    ['POST', '/api/v1/stacks/apply'],
    ['POST', '/api/v1/stacks/rollback'],
    ['GET', hostSource + '/approvals'],
    ['POST', hostSource + '/review', { $type: 'Comparison' }],
  ]) {
    const refused = await guestRequest(method, path, {origin: 'https://unrelated.test', data});
    expect(refused.status()).toBe(403);
  }
  console.log('Browser trusted origin and cross-origin refusals passed');
  const inspectProject = async () => {
    const response = await guestRequest('GET', inventoryPath);
    expect(response.status()).toBe(200);
    const { containers } = await response.json();
    return containers.filter(c => c.stack === 'family_photos')
      .map(({name, id, containerId, state, stackId}) => ({name:name.replace(/^\//, ''), id, containerId, state, stackId}))
      .sort((a,b) => a.name.localeCompare(b.name));
  };
  const initial = await inspectProject();
  expect(initial.map(c => [c.name, c.state, c.stackId])).toEqual([
    ['family_photos-web-1', 'Running', null],
    ['family_photos-worker-1', 'Running', null],
  ]);
  const stop = await guestRequest('PATCH', '/api/v1/containers/stop', {data: [initial[1].id]});
  expect(stop.status()).toBe(204);
  const stopped = [initial[0], {...initial[1], state:'Exited'}];
  await expect.poll(inspectProject, {timeout:20000}).toEqual(stopped);
  await select('Docker Resources');
  await page.getByRole('row').filter({hasText:'family_photos'}).getByRole('button',{name:'Open menu'}).click();
  await select('Import Stack');
  await choose();
  await click('Use selection');
  await click('Import Project');
  await page.getByRole('dialog').getByRole('textbox').fill('family_photos');
  await click('Import');
  await visible('Imported · No Citadel deployment yet');
  await services();
  const imported = await inspectProject();
  expect(imported[0].stackId).toBeTruthy();
  expect(imported).toEqual(stopped.map(c => ({...c, stackId:imported[0].stackId})));
  console.log('Browser running and stopped import and Created services passed');
} finally {
  await browser.close();
}
