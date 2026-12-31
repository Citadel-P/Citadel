import { PlatformConnectorType, PlatformStatus, PlatformType } from '@/api/generated/api.types';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { useHTTPErrorHandler } from '@/lib/hooks';
import { createPlatform } from '@/test/factories/resources';
import { createQueryClient } from '@/query-client-wrapper';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { Route, Routes } from 'react-router';
import { toast } from 'sonner';
import { PlatformForm } from './form';
import { PlatformFormComponents } from './index';

vi.mock('@/lib/monaco', () => ({
  MonacoDiff: () => null,
  MonacoEditor: ({ value }: { value: string }) => <pre data-testid="agent-install-command">{value}</pre>,
}));

it.each([PlatformType.Docker, PlatformType.DockerSwarm])(
  'creates a Local %s platform without requesting Agent setup',
  async (type) => {
    const errorToast = vi.spyOn(toast, 'error');
    const platform = createPlatform({ type, connectorType: PlatformConnectorType.Local });
    let created = false;
    let payload: unknown;
    const agentSetup = vi.fn(() => HttpResponse.error());
    server.use(
      http.get('http://localhost/api/v1/platforms', () => HttpResponse.json({ platforms: created ? [platform] : [] })),
      http.get('http://localhost/api/v1/tags', () => HttpResponse.json({ tags: [] })),
      http.get('http://localhost/api/v1/platforms/agent/setup', agentSetup),
      http.post('http://localhost/api/v1/platforms', async ({ request }) => {
        payload = await request.json();
        created = true;
        return HttpResponse.json(platform);
      }),
    );
    function App() {
      useHTTPErrorHandler();
      return (
        <Routes>
          <Route path="/platforms/add" element={<PlatformForm mode="add" />} />
          <Route path="/platforms" element={<p>Platforms list</p>} />
        </Routes>
      );
    }
    const { user, queryClient } = renderCitadel(<App />, { route: '/platforms/add' });
    await waitFor(() => expect(queryClient.getQueryState(['listPlatforms', {}])?.status).toBe('success'));
    expect(screen.queryByText('Maintenance windows')).not.toBeInTheDocument();
    await user.type(screen.getByRole('textbox', { name: /Name/ }), 'demo-platform');
    if (type === PlatformType.DockerSwarm) {
      expect(screen.getByRole('radio', { name: 'Docker Standalone' })).toBeChecked();
      await user.click(screen.getByRole('radio', { name: 'Docker Swarm' }));
    }
    // Use the real FormShell: resetting its edits after save must not switch
    // the connector when the refreshed list includes the new Local platform.
    await user.click(screen.getAllByRole('button', { name: /^Save$/ })[0]);
    await screen.findByText('Platforms list');
    expect(payload).not.toHaveProperty('availability');
    expect(agentSetup).not.toHaveBeenCalled();
    expect(errorToast).not.toHaveBeenCalled();
  },
);

it('retires the one-time command when the newly created Edge Platform comes online', async () => {
  const platform = createPlatform({ connectorType: PlatformConnectorType.EdgeAgent, status: PlatformStatus.Offline });
  const url = 'http://localhost/api/v1/platforms';
  const status = vi
    .fn()
    .mockReturnValueOnce(HttpResponse.json({ connectionStatus: 'PendingEnrollment' }))
    .mockReturnValueOnce(HttpResponse.json({ connectionStatus: 'Connected', protocolVersion: 3 }));
  server.use(
    http.get(url, () => HttpResponse.json({ platforms: [] })),
    http.get('http://localhost/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.post(url, () => HttpResponse.json(platform)),
    http.get(url + '/' + platform.id + '/edge/status', status),
    http.post(url + '/' + platform.id + '/edge/enrollments', () =>
      HttpResponse.json({
        instructions: {
          coreUrl: 'https://core.test',
          dockerRunCommand: "docker run -e 'CITADEL_CORE_URL=https://core.test' agent",
        },
      }),
    ),
  );
  const form = (online: boolean) => (
    <PlatformInventoryContext.Provider
      value={{
        platforms: online ? [{ ...platform, status: PlatformStatus.Online }] : [],
        platformsLive: true,
        isLoading: false,
      }}>
      <PlatformForm mode="add" />
    </PlatformInventoryContext.Provider>
  );
  const { user, rerender } = renderCitadel(form(false));
  await user.type(await screen.findByRole('textbox', { name: /Name/ }), 'edge-test');
  await user.click(screen.getByText('Edge Agent'));
  await user.click(screen.getAllByRole('button', { name: /^Save$/ })[0]);
  expect(await screen.findByTestId('agent-install-command')).toBeVisible();
  rerender(form(true));
  expect(await screen.findByText(/Protocol v3/)).toBeVisible();
  expect(screen.queryByTestId('agent-install-command')).not.toBeInTheDocument();
  expect(status).toHaveBeenCalledTimes(2);
});

it('locks the Agent address until the Platform has resumed', async () => {
  const platform = createPlatform({ connectorType: PlatformConnectorType.Agent, status: PlatformStatus.Maintenance });
  const url = 'http://localhost/api/v1/platforms';
  server.use(
    http.get(url, () => HttpResponse.json({ platforms: [platform] })),
    http.get(url + '/agent/setup', () => HttpResponse.json({ agentId: platform.id, requiresTls: true })),
  );
  renderCitadel(<PlatformForm mode="edit" resource={platform} />);
  expect(await screen.findByRole('textbox', { name: 'Agent Address' })).toBeDisabled();
});

it('keeps enrollment read-only without Platform Write', async () => {
  const platform = createPlatform({ connectorType: PlatformConnectorType.EdgeAgent });
  const url = 'http://localhost/api/v1/platforms';
  server.use(
    http.get(url, () => HttpResponse.json({ platforms: [platform] })),
    http.get(url + '/' + platform.id + '/edge/status', () =>
      HttpResponse.json({ connectionStatus: 'PendingEnrollment' }),
    ),
  );
  renderCitadel(<PlatformForm mode="edit" resource={platform} disabled />);
  expect(await screen.findByRole('button', { name: 'Generate Enrollment Token' })).toBeDisabled();
});

it('keeps the automatically generated Agent ID in the install command, restored draft and create request', async () => {
  const local = createPlatform({ connectorType: PlatformConnectorType.Local });
  const auth = { accessToken: `x.${btoa(JSON.stringify({ sub: 'agent-setup-user', iss: 'test' }))}.x` };
  let submitted: any;
  server.use(
    http.get('http://localhost/api/v1/platforms', () => HttpResponse.json({ platforms: [local] })),
    http.get('http://localhost/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.get('http://localhost/api/v1/platforms/agent/setup', ({ request }) => {
      const agentId = new URL(request.url).searchParams.get('agentId');
      return HttpResponse.json({
        agentId,
        hubPublicKey: 'public',
        requiresTls: false,
        dockerRunCommand: `docker run -e CITADEL_AGENT_ID="${agentId}" agent`,
      });
    }),
    http.post('http://localhost/api/v1/platforms', async ({ request }) => {
      submitted = await request.json();
      return HttpResponse.json(createPlatform({ id: submitted.agentId, connectorType: PlatformConnectorType.Agent }));
    }),
  );
  const first = renderCitadel(<PlatformForm mode="add" />, { auth });
  await screen.findByRole('textbox', { name: 'Agent Address' });
  await first.user.type(screen.getByRole('textbox', { name: /Name/ }), 'direct-agent');
  await first.user.type(screen.getByRole('textbox', { name: 'Agent Address' }), 'http://localhost:9001');
  const command = await screen.findByTestId('agent-install-command');
  await waitFor(() => expect(command.textContent).toMatch(/CITADEL_AGENT_ID="[0-9a-f-]{36}"/));
  const originalCommand = command.textContent!;
  const agentId = originalCommand.match(/CITADEL_AGENT_ID="([^"]+)"/)![1];
  expect(agentId).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  first.unmount();
  const second = renderCitadel(<PlatformForm mode="add" />, { auth });
  await waitFor(() => expect(screen.getByRole('textbox', { name: /Name/ })).toHaveValue('direct-agent'));
  await waitFor(() => expect(screen.getByTestId('agent-install-command').textContent).toBe(originalCommand));
  await second.user.click(screen.getAllByRole('button', { name: /^Save$/ })[0]);
  await waitFor(() => expect(submitted?.agentId).toBe(agentId));
  expect(submitted.address).toBe('http://localhost:9001');
});

it.each([PlatformStatus.Disabled, PlatformStatus.Maintenance])(
  'links the %s banner to the matching Advanced settings for administrators only',
  async (status) => {
    const manual = status === PlatformStatus.Disabled;
    const platform = createPlatform({ status, availability: { enabled: !manual, windows: [] } });
    server.use(http.get('http://localhost/api/v1/platforms', () => HttpResponse.json({ platforms: [platform] })));
    const Config = PlatformFormComponents.EditForm!.Tabs[0].Content;
    const mount = (isAdministrator: boolean) => {
      const queryClient = createQueryClient();
      queryClient.setQueryData(['getCurrentProfile', {}], { data: { authorization: { isAdministrator } } });
      return renderCitadel(<Config resource={platform} />, { queryClient });
    };
    const title = manual ? 'Platform disabled' : 'Maintenance in progress';
    const name = manual ? 'Manage availability' : 'Manage windows';
    const reader = mount(false);
    expect(screen.getByText(title)).toBeVisible();
    expect(screen.queryByRole('button', { name })).not.toBeInTheDocument();
    reader.unmount();

    const admin = mount(true);
    await admin.user.click(screen.getByRole('button', { name }));
    const control = manual ? screen.getByRole('switch') : screen.getByRole('button', { name: 'Add Window' });
    expect(control).toHaveFocus();
  },
);

it.each([false, true])('limits maintenance settings to administrators (admin=%s)', async (isAdministrator) => {
  const platform = createPlatform({ connectorType: PlatformConnectorType.Local });
  const queryClient = createQueryClient();
  queryClient.setQueryData(['getCurrentProfile', {}], { data: { authorization: { isAdministrator } } });
  const url = 'http://localhost/api/v1/platforms';
  const save = vi.fn();
  server.use(
    http.get(url, () => HttpResponse.json({ platforms: [platform] })),
    http.patch(url + '/' + platform.id, async ({ request }) => {
      const input = await request.json();
      save(input);
      return HttpResponse.json({ ...platform, status: PlatformStatus.Disabled });
    }),
  );
  const { user } = renderCitadel(<PlatformForm mode="edit" resource={platform} />, { queryClient });
  await waitFor(() => expect(queryClient.getQueryState(['listPlatforms', {}])?.status).toBe('success'));
  if (!isAdministrator) {
    expect(screen.queryByText('Enabled')).not.toBeInTheDocument();
    expect(screen.queryByText('Maintenance windows')).not.toBeInTheDocument();
    return;
  }
  await user.click(await screen.findByRole('switch'));
  expect(screen.getByRole('radio', { name: 'Manually' })).toBeChecked();
  expect(screen.queryByLabelText('Resume date and time')).not.toBeInTheDocument();
  await user.click(await screen.findByRole('radio', { name: '1 hour' }));
  expect(screen.getByRole('radio', { name: '1 hour' })).toBeChecked();
  expect(screen.getByText(/Manual pause ends/)).toBeVisible();
  await user.type(screen.getByPlaceholderText(/Optional, visible/), 'Upgrade');
  await user.click(screen.getAllByRole('button', { name: /^Save$/i })[0]);
  await waitFor(() =>
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        availability: { enabled: false, reason: 'Upgrade', windows: [], resumeAt: expect.any(String) },
      }),
    ),
  );
  expect(Date.parse(save.mock.calls[0][0].availability.resumeAt) - Date.now()).toBeGreaterThan(3500000);
  expect(save.mock.calls[0][0]).not.toHaveProperty('resumePreset');
});

it('restores a manual pause with its exact deadline and lets the user clear or discard it', async () => {
  const platform = createPlatform();
  server.use(http.get('http://localhost/api/v1/platforms', () => HttpResponse.json({ platforms: [platform] })));
  const mount = () => {
    const queryClient = createQueryClient();
    queryClient.setQueryData(['getCurrentProfile', {}], { data: { authorization: { isAdministrator: true } } });
    const auth = { accessToken: `x.${btoa(JSON.stringify({ sub: 'platform-admin' }))}.x` };
    return renderCitadel(<PlatformForm mode="edit" resource={platform} />, { queryClient, auth });
  };
  const first = mount();
  await first.user.click(await screen.findByRole('switch'));
  await first.user.click(screen.getByRole('radio', { name: '1 hour' }));
  const expectedTime = screen.getByText(/Manual pause ends/).textContent;
  first.unmount();

  const restored = mount();
  expect(await screen.findByRole('radio', { name: '1 hour' })).toBeChecked();
  expect(screen.getByText(/Manual pause ends/).textContent).toBe(expectedTime);
  await restored.user.click(screen.getByRole('radio', { name: 'Custom' }));
  const deadline = screen.getByLabelText('Resume date and time');
  fireEvent.change(deadline, { target: { value: '2020-03-01T10:00' } });
  expect(screen.getByText('Choose a future date and time.')).toBeVisible();
  restored.unmount();

  const expired = mount();
  await expired.user.click((await screen.findAllByRole('button', { name: 'Review errors' }))[0]);
  expect(screen.getByText('Choose a future date and time.')).toBeVisible();
  fireEvent.change(screen.getByLabelText('Resume date and time'), { target: { value: '2099-03-01T10:00' } });
  await expired.user.type(screen.getByPlaceholderText(/Optional, visible/), 'Updates');
  expired.unmount();

  const second = mount();
  expect(await screen.findByText(/Restored your settings/)).toBeVisible();
  expect(screen.getByRole('switch')).not.toBeChecked();
  expect(screen.getByLabelText('Resume date and time')).toHaveValue('2099-03-01T10:00');
  expect(screen.getByPlaceholderText(/Optional, visible/)).toHaveValue('Updates');
  await second.user.click(screen.getByRole('radio', { name: 'Manually' }));
  expect(screen.queryByLabelText('Resume date and time')).not.toBeInTheDocument();
  await second.user.click(screen.getByRole('button', { name: 'Discard draft' }));
  expect(screen.getByRole('switch')).toBeChecked();
});

it.each(['add', 'edit'] as const)(
  'restores and saves an overnight window through the shared quiet hours editor on %s',
  async (mode) => {
    const platform = createPlatform({ connectorType: PlatformConnectorType.Local });
    const queryClient = createQueryClient();
    queryClient.setQueryData(['getCurrentProfile', {}], { data: { authorization: { isAdministrator: true } } });
    const url = 'http://localhost/api/v1/platforms';
    const save = vi.fn();
    const respond = async ({ request }: { request: Request }) => {
      save(await request.json());
      return HttpResponse.json(platform);
    };
    server.use(
      http.get(url, () => HttpResponse.json({ platforms: mode === 'add' ? [] : [platform] })),
      http.get('http://localhost/api/v1/tags', () => HttpResponse.json({ tags: [] })),
      http.patch(url + '/' + platform.id, respond),
      http.post(url, respond),
    );
    const auth = { accessToken: `x.${btoa(JSON.stringify({ sub: 'platform-admin' }))}.x` };
    const mount = () =>
      renderCitadel(<PlatformForm mode={mode} resource={mode === 'edit' ? platform : undefined} />, {
        queryClient,
        auth,
      });
    const { user, unmount } = mount();
    const advanced = (await screen.findByRole('heading', { name: 'Advanced' })).parentElement!;
    expect(within(advanced).getByRole('heading', { name: 'Platform availability' })).toBeVisible();
    expect(within(advanced).getByRole('switch', { name: 'Enabled' })).toBeChecked();
    expect(within(advanced).getByText('Maintenance windows')).toBeVisible();
    if (mode === 'add') {
      const enabled = await screen.findByRole('switch');
      expect(enabled).toBeChecked();
      await user.click(enabled);
      expect(await screen.findByText(/checks Docker once during registration/)).toBeVisible();
      await user.click(screen.getByRole('switch'));
      await user.type(screen.getByRole('textbox', { name: /Name/ }), 'new-platform');
    }
    expect(await screen.findByText('0 of 32 windows')).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Add Window' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Add Maintenance Window' }));
    await user.type(dialog.getByLabelText('Window Name'), 'Nightly');
    fireEvent.change(dialog.getByLabelText('Start Time'), { target: { value: '23:00' } });
    await user.click(dialog.getByRole('button', { name: 'Save' }));
    await screen.findByText('Nightly');
    unmount();
    const restored = mount();
    expect(await screen.findByText('Nightly')).toBeVisible();
    await restored.user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          availability: expect.objectContaining({
            enabled: true,
            windows: [
              expect.objectContaining({ $type: 'Daily', name: 'Nightly', startTime: '23:00', endTime: '01:00' }),
            ],
          }),
        }),
      ),
    );
  },
);
