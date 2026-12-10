import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { chromium, expect } from '@playwright/test';

const frontend = new URL('../../src/frontend/', import.meta.url);
const { createServer } = await import(createRequire(new URL('package.json', frontend)).resolve('vite'));

// Mount the shared viewer with the application's actual CSS and container toolbar.
test('container log actions remain reachable with empty, short and scrolling output', async (t) => {
  const cacheDir = await mkdtemp(join(tmpdir(), 'citadel-log-viewer-'));
  const vite = await createServer({
    cacheDir,
    root: fileURLToPath(frontend),
    logLevel: 'error',
    server: { host: '127.0.0.1', port: 0 },
    plugins: [
      {
        name: 'log-viewer-fixture',
        enforce: 'pre',
        transform(_, id) {
          if (!id.endsWith('/src/main.tsx')) return;
          return `
          import { useState } from 'react';
          import { createRoot } from 'react-dom/client';
          import { LogViewer } from '@/components/custom/log-viewer';
          import './main.css';
          function Fixture() {
            const count = Number(new URLSearchParams(location.search).get('rows'));
            const [logs, setLogs] = useState(() => Array.from({ length: count }, (_, i) => 'Log entry ' + i));
            return <LogViewer logs={logs} timeStamps allowWrap onClear={() => setLogs([])} emptyMessage="No output" />;
          }
          createRoot(document.getElementById('root')).render(<Fixture />);
        `;
        },
      },
    ],
  });
  t.after(async () => {
    await vite.close();
    await rm(cacheDir, { recursive: true, force: true });
  });
  await vite.listen();
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage();
  for (const count of [0, 1, 200]) {
    await page.goto(vite.resolvedUrls.local[0] + '?rows=' + count);
    const viewer = page.locator('[data-slot="log-viewer"]');
    const actions = ['Wrap Lines', 'Search logs', 'Clear Console'];
    for (const name of actions) {
      const button = viewer.getByRole('button', { name, exact: true });
      await expect(button).toBeInViewport({ ratio: 1 });
    }
    if (count === 200) {
      const scroll = viewer.locator('.overflow-auto');
      await expect.poll(() => scroll.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
      await scroll.evaluate((el) => {
        el.scrollTop = 100;
      });
      expect(await scroll.evaluate((el) => el.scrollTop)).toBe(100);
    }
    await viewer.getByRole('button', { name: 'Wrap Lines' }).click();
    await viewer.getByRole('button', { name: 'Search logs' }).click();
    await viewer.getByRole('textbox', { name: 'Search logs' }).press('Escape');
    await viewer.getByRole('button', { name: 'Clear Console' }).click();
    await expect(viewer.getByText('No output')).toBeVisible();
  }
});
