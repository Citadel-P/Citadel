import { act, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { http, HttpResponse } from 'msw';
import { server } from '@/test/server';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { InstanceTools, SopsInstallControl } from './tools';

const tools = 'http://localhost/api/v1/instance/tools';
const url = `${tools}/sops`;
const missing = {
  ready: false,
  canManage: true,
  approvedVersion: '3.13.3',
  state: 'Not installed',
  size: 4,
  architecture: 'amd64',
  revision: '',
};
const installed = { ...missing, ready: true, state: 'Installed', version: '3.13.3', revision: 'approved' };

it('keeps optional tools below the Core inventory and shows the approved install version', async () => {
  server.use(
    http.get(tools, () =>
      HttpResponse.json([
        { name: 'Compose', bundled: true, version: '5.8.1' },
        { name: 'Git', bundled: false, version: null },
      ]),
    ),
    http.get(url, () => HttpResponse.json(missing)),
  );
  renderCitadel(<InstanceTools />);
  const table = await screen.findByRole('table', { name: 'Core tools' });
  const [, compose, git, sops] = within(table).getAllByRole('row');
  expect(compose).toHaveTextContent('Compose');
  expect(git).toHaveTextContent('Externally managed');
  expect(git).toHaveTextContent('Unavailable');
  expect(within(git).queryByRole('button')).not.toBeInTheDocument();
  expect(sops).toHaveTextContent('SOPS');
  expect(sops).toHaveTextContent('Optional');
  expect(within(sops).getByRole('button', { name: 'Install v3.13.3' })).toBeEnabled();
});

it('distinguishes the installed version from the available SOPS update', async () => {
  server.use(
    http.get(tools, () => HttpResponse.json([])),
    http.get(url, () => HttpResponse.json({ ...installed, state: 'Update available', version: '3.13.2' })),
  );
  renderCitadel(<InstanceTools />);
  const row = await screen.findByRole('row', { name: /SOPS/ });
  expect(within(row).getByRole('cell', { name: '3.13.2' })).toBeVisible();
  expect(within(row).getByText('Update available')).toHaveClass('text-status-info-foreground');
  expect(within(row).getByRole('button', { name: 'Update v3.13.3' })).toBeEnabled();
  expect(within(row).getByRole('button', { name: 'Remove' })).toBeEnabled();
});

it('shows only a lock for bundled tools and confirms before removing SOPS', async () => {
  const user = userEvent.setup();
  const remove = vi.fn();
  server.use(
    http.get(tools, () => HttpResponse.json([{ name: 'Restic', bundled: true, version: '0.18.0' }])),
    http.get(url, () => HttpResponse.json(remove.mock.calls.length ? missing : installed)),
    http.post(`${url}/remove`, () => {
      remove();
      return HttpResponse.json(missing);
    }),
  );
  renderCitadel(<InstanceTools />);
  const bundled = await screen.findByRole('row', { name: /Restic/ });
  expect(screen.getAllByRole('row').at(-1)).toHaveTextContent('SOPS');
  expect(within(bundled).getByLabelText('Managed by the Citadel image')).toBeInTheDocument();
  expect(within(bundled).queryByRole('button')).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Remove' }));
  const dialog = await screen.findByRole('dialog');
  expect(dialog).toHaveTextContent('Rolling back');
  expect(within(dialog).queryByRole('button', { name: 'Install from local file' })).not.toBeInTheDocument();
  expect(remove).not.toHaveBeenCalled();
  await user.click(within(dialog).getByRole('button', { name: 'Remove SOPS' }));
  expect(await screen.findByText('Not installed')).toBeInTheDocument();
  expect(remove).toHaveBeenCalledOnce();
});

it.each(['install', 'remove'])('preserves the %s warning after the tool status changes', async (action) => {
  const removing = action === 'remove';
  let current = removing ? installed : missing;
  const change = vi.fn();
  server.use(
    http.get(tools, () => HttpResponse.json([])),
    http.get(url, () => HttpResponse.json(current)),
    http.post(`${url}/${action}`, () => {
      current = removing ? missing : installed;
      change();
      return HttpResponse.json({ detail: 'Check the tools volume after restart.' }, { status: 409 });
    }),
  );
  const { user } = renderCitadel(<InstanceTools />);
  await user.click(await screen.findByRole('button', { name: removing ? 'Remove' : 'Install v3.13.3' }));
  const dialog = within(await screen.findByRole('dialog'));
  await user.click(dialog.getByRole('button', { name: removing ? 'Remove SOPS' : 'Install' }));
  expect(await screen.findByText(removing ? 'Not installed' : 'Installed')).toBeVisible();
  expect(await screen.findByRole('alert')).toHaveTextContent('Check the tools volume after restart.');
  expect(dialog.queryByRole('button', { name: 'Retry' })).toBeNull();
  await user.click(dialog.getByRole('button', { name: 'Done' }));
  expect(await screen.findByRole('button', { name: removing ? 'Install v3.13.3' : 'Remove' })).toBeEnabled();
  expect(change).toHaveBeenCalledOnce();
});

it('checks readiness without requesting a credential and resumes after the administrator installs it', async () => {
  const user = userEvent.setup();
  const ready = vi.fn();
  let available = false;
  server.use(http.get(url, () => HttpResponse.json({ canManage: false, ready: available, revision: '' })));
  renderCitadel(<SopsInstallControl onReady={ready}>Connect credential</SopsInstallControl>);
  await user.click(screen.getByRole('button', { name: 'Connect credential' }));
  const dialog = await screen.findByRole('dialog');
  expect(dialog).toHaveTextContent('Ask an administrator to install SOPS');
  expect(within(dialog).queryByRole('button', { name: 'Install from local file' })).not.toBeInTheDocument();
  expect(ready).not.toHaveBeenCalled();
  available = true;
  await user.click(within(dialog).getByRole('button', { name: 'Check again' }));
  await waitFor(() => expect(ready).toHaveBeenCalledOnce());
});

it('refreshes an open non-admin prompt when another session installs SOPS', async () => {
  const fake = new FakeRealtimeConnection();
  const ready = vi.fn();
  let available = false;
  server.use(http.get(url, () => HttpResponse.json({ canManage: false, ready: available, revision: '' })));
  const { user } = renderCitadel(<SopsInstallControl onReady={ready}>Connect credential</SopsInstallControl>, {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  await user.click(screen.getByRole('button', { name: 'Connect credential' }));
  const dialog = within(await screen.findByRole('dialog'));
  expect(dialog.getByText('Ask an administrator to install SOPS')).toBeVisible();
  available = true;
  act(() => fake.emit('InstanceToolsChanged'));
  expect(await dialog.findByText('SOPS is ready')).toBeVisible();
  expect(ready).not.toHaveBeenCalled();
  await user.click(dialog.getByRole('button', { name: 'Continue' }));
  await waitFor(() => expect(ready).toHaveBeenCalledOnce());
});

it('ignores a refresh that started before installation when resuming the credential form', async () => {
  const fake = new FakeRealtimeConnection();
  const ready = vi.fn();
  const install = vi.fn();
  let release!: () => void;
  const delayed = new Promise<void>((resolve) => {
    release = resolve;
  });
  let checks = 0;
  server.use(
    http.get(url, async () => {
      const current = install.mock.calls.length ? installed : missing;
      if (++checks === 2) await delayed;
      return HttpResponse.json(current);
    }),
    http.post(`${url}/install`, () => {
      install();
      return HttpResponse.json(installed);
    }),
  );
  const { user } = renderCitadel(<SopsInstallControl onReady={ready}>Connect</SopsInstallControl>, {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  try {
    await user.click(screen.getByRole('button', { name: 'Connect' }));
    const dialog = within(await screen.findByRole('dialog'));
    act(() => fake.emit('InstanceToolsChanged'));
    await waitFor(() => expect(checks).toBe(2));
    await user.click(dialog.getByRole('button', { name: 'Install and continue' }));
    await waitFor(() => expect(ready).toHaveBeenCalledOnce());
    expect(install).toHaveBeenCalledOnce();
  } finally {
    release();
  }
});

it('checks actual status after an ambiguous install response before retrying', async () => {
  const install = vi.fn();
  const ready = vi.fn();
  server.use(
    http.get(url, () => HttpResponse.json(install.mock.calls.length ? installed : missing)),
    http.post(`${url}/install`, () => {
      install();
      return HttpResponse.json({ detail: 'Check the tools directory.' }, { status: 409 });
    }),
  );
  const { user } = renderCitadel(<SopsInstallControl onReady={ready}>Connect</SopsInstallControl>);
  await user.click(screen.getByRole('button', { name: 'Connect' }));
  const dialog = within(await screen.findByRole('dialog'));
  await user.click(dialog.getByRole('button', { name: 'Install and continue' }));
  expect(await dialog.findByRole('alert')).toHaveTextContent('Check the tools directory.');
  expect(ready).not.toHaveBeenCalled();
  await user.click(dialog.getByRole('button', { name: 'Retry' }));
  await waitFor(() => expect(ready).toHaveBeenCalledOnce());
  expect(install).toHaveBeenCalledOnce();
});

it('installs only on explicit approval and retries a failed installation before continuing', async () => {
  const user = userEvent.setup();
  const ready = vi.fn();
  const install = vi.fn();
  server.use(
    http.get(url, () => HttpResponse.json(install.mock.calls.length === 2 ? installed : missing)),
    http.post(`${url}/install`, () => {
      install();
      return install.mock.calls.length === 1
        ? HttpResponse.json({ detail: 'Check the download.' }, { status: 409 })
        : HttpResponse.json(installed);
    }),
  );
  renderCitadel(<SopsInstallControl onReady={ready}>Import age key</SopsInstallControl>);
  await user.click(screen.getByRole('button', { name: 'Import age key' }));
  const dialog = await screen.findByRole('dialog');
  expect(install).not.toHaveBeenCalled();
  expect(dialog).toHaveTextContent('download and verify the release from GitHub');
  expect(within(dialog).queryByLabelText(/Offline binary/)).not.toBeInTheDocument();
  await user.click(within(dialog).getByRole('button', { name: 'Install and continue' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Check the download.');
  expect(ready).not.toHaveBeenCalled();
  await user.click(within(dialog).getByRole('button', { name: 'Retry' }));
  await waitFor(() => expect(ready).toHaveBeenCalledOnce());
});

it('requires a file in local mode and discards it when switching back to GitHub', async () => {
  const user = userEvent.setup();
  const download = vi.fn();
  server.use(
    http.get(url, () => HttpResponse.json(download.mock.calls.length ? installed : missing)),
    http.post(`${url}/install`, () => {
      download();
      return HttpResponse.json(installed);
    }),
  );
  renderCitadel(<SopsInstallControl>Install SOPS</SopsInstallControl>);
  await user.click(screen.getByRole('button', { name: 'Install SOPS' }));
  const dialog = within(await screen.findByRole('dialog'));
  const toggle = dialog.getByRole('button', { name: 'Install from local file', expanded: false });
  const install = dialog.getByRole('button', { name: 'Install' });
  await user.click(toggle);
  expect(install).toBeDisabled();
  await user.upload(dialog.getByLabelText(/Offline binary/), new File(['sops'], 'sops'));
  expect(install).toBeEnabled();
  await user.click(toggle);
  expect(dialog.queryByLabelText(/Offline binary/)).not.toBeInTheDocument();
  await user.click(toggle);
  expect(install).toBeDisabled();
  await user.click(toggle);
  await user.click(install);
  await waitFor(() => expect(download).toHaveBeenCalledOnce());
  await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
});

it('rejects a wrong-size offline upload before contacting Core and cancels without proceeding', async () => {
  const user = userEvent.setup();
  const ready = vi.fn();
  server.use(http.get(url, () => HttpResponse.json({ ...missing, state: 'Damaged' })));
  renderCitadel(<SopsInstallControl onReady={ready}>Connect</SopsInstallControl>);
  await user.click(screen.getByRole('button', { name: 'Connect' }));
  const dialog = await screen.findByRole('dialog');
  await user.click(within(dialog).getByRole('button', { name: 'Install from local file' }));
  await user.upload(within(dialog).getByLabelText(/Offline binary/), new File(['wrong'], 'sops'));
  expect(within(dialog).getByRole('button', { name: 'Reinstall and continue' })).toBeDisabled();
  await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
  expect(ready).not.toHaveBeenCalled();
});

it('retries only the readiness check after a successful offline install', async () => {
  const user = userEvent.setup();
  const ready = vi.fn();
  const binary = new File([new Uint8Array([0, 255, 1, 5])], 'custom-name');
  let checks = 0;
  server.use(
    http.get(url, () => {
      checks++;
      if (checks === 2) return new HttpResponse(null, { status: 503 });
      return HttpResponse.json(checks === 1 ? missing : installed);
    }),
  );
  const upload = vi.fn();
  const fetch = globalThis.fetch;
  const capture = vi.spyOn(globalThis, 'fetch').mockImplementation((input, init) => {
    if (input !== `${url}/offline`) return fetch(input, init);
    upload(init);
    return Promise.resolve(Response.json(installed));
  });
  try {
    renderCitadel(<SopsInstallControl onReady={ready}>Connect</SopsInstallControl>);
    await user.click(screen.getByRole('button', { name: 'Connect' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByRole('button', { name: 'Install from local file' }));
    await user.upload(within(dialog).getByLabelText(/Offline binary/), binary);
    await user.click(within(dialog).getByRole('button', { name: 'Install and continue' }));
    const retry = await within(dialog).findByRole('button', { name: 'Retry' });
    expect(retry).toBeEnabled();
    expect(ready).not.toHaveBeenCalled();
    await user.click(retry);
    await waitFor(() => expect(ready).toHaveBeenCalledOnce());
    expect(upload).toHaveBeenCalledOnce();
    const [request] = upload.mock.calls[0];
    expect(request.body).toBe(binary);
    expect(request.headers).toEqual({
      Authorization: 'Bearer test-access-token',
      'Content-Type': 'application/octet-stream',
    });
  } finally {
    capture.mockRestore();
  }
});
