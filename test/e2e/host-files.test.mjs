import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { chromium, expect } from '@playwright/test';

const frontend = new URL('../../src/frontend/', import.meta.url);
const { createServer } = await import(createRequire(new URL('package.json', frontend)).resolve('vite'));

test('Host file editor, Monaco draft and banner comparisons, and private save', async (t) => {
  const cacheDir = await mkdtemp(join(tmpdir(), 'citadel-stack-files-'));
  const server = await createServer({
    cacheDir,
    root: fileURLToPath(frontend),
    logLevel: 'error',
    server: { host: '127.0.0.1', port: 0, hmr: false },
    plugins: [
      {
        name: 'host-files-fixture',
        enforce: 'pre',
        transform(_, id) {
          if (!id.endsWith('/src/main.tsx')) return;
          return `
          import { createRoot } from 'react-dom/client';
          import { createMemoryRouter, RouterProvider } from 'react-router';
          import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
          import { useRead } from '@/lib/hooks';
          import { ApiClientContext } from '@/api/api-client-context';
          import { createApiClient } from '@/api/api-client-provider';
          import { AppearanceContext } from '@/lib/appearance/appearance-context';
          import { FormShell, defineField } from '@/components/custom/form-builder';
          import { HostEditor, useHostEditor, HostDraftPreview } from '@/features/stacks/form/host-editor';
          import { HostAction, HostStatus } from '@/features/stacks/form/host-actions';
          import './main.css';
          const client = new QueryClient();
          const stack = {
            id: 'stack',
            platformId: 'platform',
            rowVersion: 3,
            stackSource: 'Host',
            name: 'Storage',
            status: 'Created',
            capabilities: { canRead: true, canApply: true, canWrite: true, canViewResourceBindings: true, canRevealPrivateEnvFiles: true },
            spec: { $type: 'Host', changedFiles: [] },
          };
          window.hostChanged = () => client.setQueryData(['getStack', { stackId: stack.id }], {
            data: { ...stack, spec: { ...stack.spec, changedFiles: ['.env'] } },
          });
          function Banner() {
            const { data } = useRead('getStack', { stackId: stack.id }, { enabled: false });
            return <HostStatus stack={data?.data ?? stack} />;
          }
          function EditorForm() {
            const controller = useHostEditor();
            return <FormShell mode="edit" saveLabel="Save Changes"
              original={{ files: '' }} update={{}} setUpdate={() => {}}
              pendingChanges={controller.pendingChanges} saveDisabled={controller.saveDisabled}
              onSave={() => controller.save()} onReset={controller.reset}
              renderPreview={(settings) => <HostDraftPreview controller={controller} platformId="platform" stackId="stack" settings={settings} />}
              schema={{ General: { items: [defineField({ key: 'files', label: 'Files', render: () => (
                <HostEditor controller={controller} firstPath="compose.yaml" request={{ stackId: 'stack' }}
                  platformId="platform" rowVersion={3} writable canView />
              ) })] } }}
            />;
          }
          const router = createMemoryRouter([{ path: '/', element: (
              <QueryClientProvider client={client}>
                <ApiClientContext.Provider value={{ apiClient: createApiClient(location.origin) }}>
                  <AppearanceContext.Provider value={{ effectiveMode: 'light' }}>
                    <div className="p-6">
                      <HostAction stack={stack} action="Read" />
                      <Banner />
                      <EditorForm />
                    </div>
                  </AppearanceContext.Provider>
                </ApiClientContext.Provider>
              </QueryClientProvider>
          ) }]);
          createRoot(document.getElementById('root')).render(<RouterProvider router={router} />);
        `;
        },
      },
    ],
  });
  t.after(async () => {
    await server.close();
    await rm(cacheDir, { recursive: true, force: true });
  });
  await server.listen();
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.stack ?? e.message));
  page.setDefaultTimeout(45000);
  const docs = [
    { path: 'compose.yaml', role: 'compose', content: 'services:\n  photos:\n    image: nginx', writable: true },
    { path: '.env', role: 'project', content: 'TITLE=photo-fixture', writable: true },
    { path: 'app.conf', role: 'configs', content: 'protected-app-config', writable: false },
  ].map((f) => ({ ...f, revision: 'initial', present: true, required: true }));
  const calls = [];
  await page.route('**/api/v1/platforms/platform/host-stack-files', async (route) => {
    const body = route.request().postDataJSON();
    calls.push(body);
    if (body.action === 'Save') {
      docs[1].content = body.edits[0].content;
      docs[1].revision = 'edited';
    }
    await route.fulfill({
      json: {
        project: 'photos',
        services: ['photos'],
        containers: [],
        changedFiles: docs[1].revision === 'edited' ? ['.env'] : [],
        revision: 'disk',
        saved: body.action === 'Save' ? ['.env'] : [],
        uncertain: [],
        files: docs.map(({ content, ...f }) => ({
          ...f,
          ...(f.path === body.path ? { content, original: 'TITLE=photo-fixture' } : {}),
        })),
      },
    });
  });
  const button = (name) => page.getByRole('button', { name, exact: true });
  const lines = page.locator('.monaco-editor .view-lines').first();
  await page.goto(server.resolvedUrls.local[0]);
  await expect(lines).toContainText('nginx', { timeout: 45000 });
  expect(calls.map((c) => c.path)).toEqual(['compose.yaml']);
  await button('.env').click();
  await expect(lines).toContainText('photo-fixture');
  await lines.click();
  await page.keyboard.press('Control+End');
  // Rapid input must survive rerenders and file switches.
  await page.keyboard.type('-modified');
  await expect(button('Deploy')).toBeDisabled();
  await button('Preview Changes').click();
  await expect(page.locator('.monaco-diff-editor .view-lines').first()).not.toBeEmpty();
  await expect(page.locator('.monaco-diff-editor')).toContainText('photo-fixture-modified');
  await expect(page.locator('.monaco-diff-editor .char-insert').first()).toBeVisible({ timeout: 15000 });
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).not.toBeVisible();
  await button('app.conf').click();
  await expect(lines).toContainText('protected-app-config');
  await button('.env').click();
  await expect(lines).toContainText('photo-fixture-modified');
  await button('Save Changes').click();
  await expect(button('Deploy')).toBeEnabled();
  await expect(button('.env')).toContainText('Changed');
  await expect(lines).toContainText('photo-fixture-modified');
  await page.evaluate(() => window.hostChanged());
  await button('View changes').click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('Initial files → Current host file');
  await expect(dialog.locator('.monaco-diff-editor')).toContainText('photo-fixture-modified');
  await expect(dialog.locator('.monaco-diff-editor .char-insert').first()).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).not.toBeVisible();
  // Closing a second preview immediately must not leave the editor unusable.
  await button('View changes').click();
  await expect(dialog.locator('.monaco-diff-editor')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).not.toBeVisible();
  await expect(lines).toContainText('photo-fixture-modified');
  expect(calls.filter((c) => c.action === 'Save')).toEqual([
    {
      action: 'Save',
      stackId: 'stack',
      rowVersion: 3,
      edits: [{ path: '.env', revision: 'initial', content: 'TITLE=photo-fixture-modified' }],
    },
  ]);
  expect(await page.evaluate(() => JSON.stringify([localStorage, sessionStorage]))).not.toContain('photo-fixture');
  expect(errors).toEqual([]);
});
