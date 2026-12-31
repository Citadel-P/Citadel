import { PlatformTransport } from './platform-transport';
import { usePlatformGroup } from './hooks/usePlatformGroup';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { act, screen, within, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import {
  PlatformConnectorType,
  PlatformStatus,
  PlatformProtection,
  type PlatformView,
} from '@/api/generated/api.types';
import { WorkloadOverridesSection } from './workload-overrides';
import { RuntimeFindings } from './runtime-findings';
import {
  PlatformSecurityCount,
  PlatformSecurityTab,
  ResourceLimitWarning,
  useWorkloadProtections,
  WorkloadProtectionsIndicator,
} from './platform-security';

vi.mock('@/features/platforms/hooks/useDockerDaemonGroup', () => ({ useDockerDaemonGroup: vi.fn() }));

it('checks edited limits against the effective workload ceiling', async () => {
  const platformId = '019fffff-0000-7000-8000-000000000001';
  const resourceId = '019fffff-0000-7000-8000-000000000002';
  const mib = 1024 * 1024;
  const platformRead = vi.fn(() => new HttpResponse(null, { status: 403 }));
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/security', platformRead),
    http.get('http://localhost/api/v1/platforms/:id/security/workloads/Deployment/:resourceId', () =>
      HttpResponse.json({
        policy: { mode: 'Enforced', restrictLimits: true, protections: [], maxMemoryBytes: 128 * mib },
        platform: { mode: 'Enforced', restrictLimits: true, protections: [], maxMemoryBytes: 64 * mib },
        overrides: { memory: { state: 'On', maximum: 128 * mib } },
      }),
    ),
  );
  function Limits({ memoryMiB }: { memoryMiB: number }) {
    const { policy } = useWorkloadProtections(platformId, 'Deployment', resourceId);
    return <ResourceLimitWarning policy={policy} limits={{ cpuCores: 0, memoryMiB }} />;
  }
  const { rerender } = renderCitadel(<Limits memoryMiB={256} />);
  expect(await screen.findByText('Memory limit: choose a finite value of 128 MiB or less.')).toBeInTheDocument();
  expect(screen.queryByText(/Platform protections/i)).toBeNull();
  rerender(<Limits memoryMiB={128} />);
  expect(screen.queryByText(/choose a finite value/i)).toBeNull();
  expect(platformRead).not.toHaveBeenCalled();
});

it('warns about the Platform limit for a new Deployment without adding an inline policy summary', async () => {
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/security', () =>
      HttpResponse.json({ policy: { mode: 'Evaluate', restrictLimits: true, protections: [], maxNanoCpus: 2e9 } }),
    ),
  );
  function NewDeployment() {
    const { policy } = useWorkloadProtections('docker-1', 'Deployment');
    return <ResourceLimitWarning policy={policy} limits={{ cpuCores: 3, memoryMiB: 0 }} />;
  }
  renderCitadel(<NewDeployment />);
  expect(await screen.findByText(/limit: choose a finite value of 2 cores or less/)).toBeVisible();
  expect(screen.queryByText(/Platform protections/i)).toBeNull();
});

it("summarizes a saved workload's Platform protections in its tab actions", async () => {
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/security/workloads/SwarmService/:resourceId', () =>
      HttpResponse.json({
        policy: {
          mode: 'Enforced',
          restrictLimits: true,
          maxMemoryBytes: 512 * 1048576,
          protections: [PlatformProtection.Privileged, PlatformProtection.HostStorage],
        },
        platform: {
          mode: 'Enforced',
          protections: [PlatformProtection.HostDevices],
          restrictLimits: true,
          maxMemoryBytes: 256 * 1048576,
        },
        overrides: { protections: { HostDevices: 'Off' }, memory: { state: 'On', maximum: 512 * 1048576 } },
      }),
    ),
  );
  const { user } = renderCitadel(
    <WorkloadProtectionsIndicator platformId="docker-1" kind="SwarmService" resourceId="service-1" />,
  );
  const trigger = await screen.findByRole('button', { name: 'Platform protections: Enforced' });
  expect(trigger.querySelector('svg.lucide-shield-check')).not.toBeNull();
  expect(trigger).toHaveClass('text-muted-foreground');
  expect(trigger).not.toHaveClass('text-status-success');
  await user.hover(trigger);
  const card = await screen.findByRole('dialog', { name: 'Platform protections' });
  expect(within(card).getByText('Enforced')).toHaveClass('bg-status-success-subtle');
  expect(within(card).getByRole('status')).toHaveTextContent('2 protections enabled');
  expect(card.querySelector('svg.lucide-shield-check')).toHaveClass('text-muted-foreground');
  expect(within(card).getByText('Blocks operations that violate a protection.')).toBeVisible();
  const section = (name: string) => within(within(card).getByRole('region', { name })).getAllByRole('listitem');
  expect(section('Host access')).toHaveLength(2);
  expect(section('Container privileges')[0]).toHaveTextContent('Block privileged execution');
  const memory = within(section('Resource limits')[0]);
  expect(memory.getByText('512 MiB per container')).toBeVisible();
  expect(memory.getByText('Override')).toHaveAttribute('title', 'Platform 256 MiB');
  expect(within(card).getByText('Override Off')).toHaveAttribute('title', 'Platform On');
  expect(within(within(card).getByRole('region', { name: 'Host access' })).getByLabelText('1 enabled')).toBeVisible();
  expect(within(card).queryByRole('link')).toBeNull();
});

it('shows the locked rule, its explanation and a link for a readable platform', async () => {
  const policy = { mode: 'Evaluate', restrictLimits: false, protections: [PlatformProtection.EngineControlMount] };
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/security/workloads/Stack/:resourceId', () =>
      HttpResponse.json({ policy, platform: policy, overrides: {} }),
    ),
  );
  const { user } = renderCitadel(
    <PlatformInventoryContext.Provider
      value={{
        platforms: [{ id: 'p' } as PlatformView],
        platformsLive: false,
        isLoading: false,
      }}>
      <WorkloadProtectionsIndicator platformId="p" kind="Stack" resourceId="s" />
    </PlatformInventoryContext.Provider>,
  );
  await user.click(await screen.findByRole('button', { name: 'Platform protections: Evaluate' }));
  const card = within(await screen.findByRole('dialog', { name: 'Platform protections' }));
  expect(card.getByText('Evaluate')).toHaveClass('bg-status-warning-subtle');
  expect(card.getByRole('status')).toHaveTextContent('1 protection enabled');
  const lock = card.getByRole('button', { name: 'Always on' });
  expect(lock).toBeVisible();
  expect(card.getByRole('heading', { name: /Host access/ })).not.toHaveClass('uppercase');
  expect(card.getByRole('listitem').querySelector('svg.lucide-check')).toHaveClass('text-muted-foreground');
  await user.hover(lock);
  expect(await screen.findByRole('tooltip')).toHaveTextContent('You can’t disable it or override it for a workload.');
  await user.unhover(lock);
  await waitFor(() => expect(screen.queryByRole('tooltip')).toBeNull());
  expect(card.getByRole('link', { name: 'View platform security' })).toHaveAttribute(
    'href',
    '/platforms/edit/p#security',
  );
  expect(card.queryByText(/Protects access to the Docker engine socket/)).toBeNull();
  await user.hover(card.getByText('Block engine-control mounts'));
  expect(await screen.findByRole('tooltip')).toHaveTextContent('Protects access to the Docker engine socket.');
});

const serveWorkloadProtections = (mode: 'Disabled' | 'Evaluate') =>
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/security/workloads/Deployment/:resourceId', () =>
      HttpResponse.json({
        policy: {
          mode,
          restrictLimits: true,
          protections: [PlatformProtection.Privileged],
          maxMemoryBytes: 64 * 1048576,
        },
        platform: { mode, protections: [], restrictLimits: true, maxNanoCpus: 2000000000 },
        overrides: { cpu: { state: 'Off' } },
      }),
    ),
  );

it('shows effective workload protections in Evaluate mode', async () => {
  serveWorkloadProtections('Evaluate');
  const { user } = renderCitadel(<WorkloadProtectionsIndicator platformId="p" kind="Deployment" resourceId="d" />);
  await user.hover(await screen.findByRole('button', { name: 'Platform protections: Evaluate' }));
  const card = within(await screen.findByRole('dialog', { name: 'Platform protections' }));
  expect(card.getByText(/Built-in safeguards can still block operations/)).toBeVisible();
  expect(
    card.getByRole('heading', { name: 'Platform protections' }).parentElement?.querySelector('svg.lucide-shield-half'),
  ).toHaveClass('text-muted-foreground');
  expect(card.getByText('Block privileged execution')).toBeVisible();
  expect(card.getByText('64 MiB per container')).toBeVisible();
  expect(card.getByText('No ceiling')).toBeVisible();
  expect(card.getByText('Override')).toHaveAttribute('title', 'Platform 2 cores');
});

it('hides the Platform protections shield when Platform security is disabled', async () => {
  serveWorkloadProtections('Disabled');
  const { queryClient } = renderCitadel(
    <WorkloadProtectionsIndicator platformId="p" kind="Deployment" resourceId="d" />,
  );
  await waitFor(() =>
    expect(queryClient.getQueryCache().findAll({ predicate: (q) => q.state.status === 'success' })).not.toHaveLength(0),
  );
  expect(screen.queryByRole('button', { name: /Platform protections/ })).toBeNull();
});

it('shows HTTP failure details and removes cached security settings when access is revoked', async () => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  const unavailable = 'The saved workload checks could not be loaded.';
  server.use(
    http.get(security, () =>
      HttpResponse.json({ revision: 1, canManage: true, policy: { mode: 'Evaluate', protections: [] } }),
    ),
    http.get(security + '/overrides', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ detail: unavailable }, { status: 503 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const { queryClient } = renderCitadel(
    <PlatformSecurityTab platform={{ id: 'docker-1', status: 'Online' } as PlatformView} />,
  );
  expect(await screen.findByText(unavailable)).toBeVisible();
  expect(await screen.findByRole('button', { name: 'Add override' })).toBeVisible();
  server.use(http.get(security, () => HttpResponse.json({ type: 'forbidden' }, { status: 403 })));
  await queryClient.invalidateQueries({ queryKey: ['getPlatformSecurity', { id: 'docker-1' }] });
  expect(await screen.findByText('You do not have permission to access this resource.')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Add override' })).toBeNull();
});

it.each([
  { options: ['name=seccomp,profile=builtin', 'name=rootless'], page: 'host-package-updates-rootless' },
  { options: ['name=rootless,version=1', 'name=userns'], page: 'host-package-updates-rootless' },
  { options: ['name=seccomp,profile=rootless'], page: 'host-package-updates' },
  { options: null, page: 'host-package-updates' },
])('links both security guides to $page for $options', async ({ options, page }) => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  server.use(
    http.get(security, () => HttpResponse.json({ policy: { mode: 'Disabled', protections: [] } })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const platform = {
    id: 'docker-1',
    status: 'Online',
    platformDescriptor: {
      $type: 'Docker',
      securityObservedAt: '2026-01-01T12:00:00Z',
      security: { securityOptions: options },
    },
  } as PlatformView;
  renderCitadel(<PlatformSecurityTab platform={platform} />);
  const url = `https://docs.citadelplane.com/operations/${page}/`;
  expect(await screen.findByRole('link', { name: 'Host setup guide' })).toHaveAttribute('href', url);
  expect(screen.getByRole('link', { name: 'Platform security guide' })).toHaveAttribute('href', url);
  expect(screen.queryByText(/Snapshot recorded/i)).not.toBeInTheDocument();
});

it('displays every protection and keeps edits in a discardable draft', async () => {
  const platform = { id: 'docker-1', status: 'Online' } as PlatformView;
  const security = 'http://localhost/api/v1/platforms/:id/security';
  server.use(
    http.get(security, () =>
      HttpResponse.json({
        revision: 1,
        canManage: true,
        policy: { mode: 'Enforced', restrictLimits: false, protections: ['Privileged'] },
      }),
    ),
    http.get(security + '/overrides', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ items: [], unevaluated: 2 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const { user } = renderCitadel(<PlatformSecurityTab platform={platform} />);
  const hostAccess = await screen.findByRole('button', { name: /^Host access/ });
  const privileges = screen.getByRole('button', { name: /^Container privileges/ });
  expect(hostAccess).toHaveTextContent('1 of 5 on');
  expect(privileges).toHaveTextContent('1 of 6 on');
  expect(hostAccess).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('switch', { name: 'Block privileged execution' })).toBeNull();
  await user.click(hostAccess);
  await user.click(privileges);
  const toggle = screen.getByRole('switch', { name: 'Block privileged execution' });
  expect(screen.getByText('Always on')).toBeVisible();
  expect(screen.queryByRole('switch', { name: 'Block engine-control mounts' })).toBeNull();
  const groups = ['Host access', 'Container privileges'].map((name) => screen.getByRole('group', { name }));
  const editableRules = groups.flatMap((group) => within(group).getAllByRole('switch'));
  expect(editableRules).toHaveLength(Object.keys(PlatformProtection).length - 1);
  expect(screen.getByRole('button', { name: 'Save protections' })).toBeDisabled();
  await user.click(toggle);
  expect(screen.getByText('Unsaved changes')).toBeVisible();
  expect(toggle).not.toBeChecked();
  expect(screen.getByRole('button', { name: 'Save protections' })).toBeEnabled();
  await user.click(toggle);
  expect(toggle).toBeChecked();
  expect(screen.queryByRole('button', { name: 'Discard changes' })).toBeNull();
  expect(screen.getByRole('button', { name: 'Save protections' })).toBeDisabled();
  await user.click(toggle);
  await user.click(screen.getByRole('button', { name: 'Discard changes' }));
  expect(toggle).toBeChecked();
  expect(screen.getByRole('button', { name: 'Save protections' })).toBeDisabled();
  await user.click(screen.getByRole('radio', { name: 'Strict' }));
  expect(screen.getByRole('switch', { name: 'Require a non-root user' })).toBeChecked();
  expect(screen.getByRole('switch', { name: 'Require a read-only root filesystem' })).toBeChecked();
  expect(await screen.findByText(/2 workloads have no complete check under the current policy/)).toBeVisible();
});

it("limits resource ceilings to Docker's minimums and the standalone host's capacity", async () => {
  const platform = { id: 'docker-1', status: 'Online', cpuCount: 12, memTotal: 16 * 1024 ** 3 } as PlatformView;
  const security = 'http://localhost/api/v1/platforms/:id/security';
  server.use(
    http.get(security, () =>
      HttpResponse.json({ revision: 1, canManage: true, policy: { mode: 'Enforced', protections: [] } }),
    ),
    http.get(security + '/overrides', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ items: [], unevaluated: 0 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const { user } = renderCitadel(<PlatformSecurityTab platform={platform} />);
  await user.click(await screen.findByRole('switch', { name: 'Restrict resource limits' }));
  const save = screen.getByRole('button', { name: 'Save protections' });
  expect(screen.getByText('Set a CPU or memory ceiling to save.')).toBeVisible();
  expect(save).toBeDisabled();
  const cpu = screen.getByLabelText('Maximum CPU (cores)');
  await user.type(cpu, '20');
  expect(cpu).toHaveAccessibleDescription("Use 12 cores or less, this host's capacity.");
  expect(save).toBeDisabled();
  await user.clear(cpu);
  await user.type(cpu, '0.001');
  expect(cpu).toHaveAccessibleDescription('Use at least 0.01 cores.');
  await user.clear(cpu);
  await user.type(cpu, '4');
  expect(cpu).not.toHaveAttribute('aria-invalid');
  const memory = screen.getByLabelText('Maximum memory (MiB)');
  await user.type(memory, '20000');
  expect(memory).toHaveAccessibleDescription("Use 16384 MiB or less, this host's capacity.");
  await user.clear(memory);
  await user.type(memory, '5');
  expect(memory).toHaveAccessibleDescription('Use at least 6 MiB.');
  for (const [value, ceiling] of [
    ['12', '16384'],
    ['0.01', '6'],
  ]) {
    await user.clear(cpu);
    await user.type(cpu, value);
    await user.clear(memory);
    await user.type(memory, ceiling);
    expect(cpu).not.toHaveAttribute('aria-invalid');
    expect(memory).not.toHaveAttribute('aria-invalid');
    expect(save).toBeEnabled();
  }
});

it.each([
  [{ cpuCount: 2 }, 'Maximum CPU (cores)', '3', "Use 2 cores or less, this host's capacity."],
  [{ memTotal: 8 * 1024 ** 3 }, 'Maximum memory (MiB)', '9000', "Use 8192 MiB or less, this host's capacity."],
])('validates each known host limit independently (%o)', async (capacity, label, value, message) => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  server.use(
    http.get(security, () =>
      HttpResponse.json({ revision: 1, canManage: true, policy: { mode: 'Enforced', protections: [] } }),
    ),
    http.get(security + '/overrides', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ items: [], unevaluated: 0 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const platform = { id: 'docker-1', status: 'Online', ...capacity } as PlatformView;
  const { user } = renderCitadel(<PlatformSecurityTab platform={platform} />);
  await user.click(await screen.findByRole('switch', { name: 'Restrict resource limits' }));
  const input = screen.getByLabelText(label);
  await user.type(input, value);
  expect(input).toHaveAccessibleDescription(message);
  expect(screen.getByRole('button', { name: 'Save protections' })).toBeDisabled();
});

it('discards an in-flight workload check when disabling the platform policy', async () => {
  const security = 'http://localhost/api/v1/platforms/p/security';
  const policy = { mode: 'Evaluate', restrictLimits: false, protections: [] };
  let release!: () => void;
  const previous = new Promise<void>((resolve) => {
    release = resolve;
  });
  const read = vi
    .fn()
    .mockImplementationOnce(async () => {
      await previous;
      return HttpResponse.json({ policy, revision: 1 });
    })
    .mockImplementation(() => HttpResponse.json({ policy: { ...policy, mode: 'Disabled' }, revision: 2 }));
  server.use(
    http.get(security, () => HttpResponse.json({ policy, revision: 1, canManage: true })),
    http.get(security + '/workloads/Stack/s', read),
    http.put(security, () =>
      HttpResponse.json({ policy: { ...policy, mode: 'Disabled' }, revision: 2, canManage: true }),
    ),
    http.get(security + '/overrides', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ items: [], unevaluated: 0 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  function Workload() {
    const { policy } = useWorkloadProtections('p', 'Stack', 's');
    return <output aria-label="Effective mode">{policy?.mode}</output>;
  }
  const { user } = renderCitadel(
    <>
      <PlatformSecurityTab platform={{ id: 'p', status: 'Online' } as PlatformView} />
      <Workload />
    </>,
  );
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  await user.click(await screen.findByRole('combobox', { name: 'Policy mode' }));
  await user.click(screen.getByRole('option', { name: /^Disabled/ }));
  await user.click(screen.getByRole('button', { name: 'Save protections' }));
  release();
  await waitFor(() => expect(screen.getByLabelText('Effective mode')).toHaveTextContent('Disabled'));
  expect(read).toHaveBeenCalledTimes(2);
});

it('keeps a saved out-of-range ceiling editable so the policy can be disabled', async () => {
  const platform = { id: 'docker-1', status: 'Online', cpuCount: 2, memTotal: 8 * 1024 ** 3 } as PlatformView;
  const security = 'http://localhost/api/v1/platforms/:id/security';
  const policy = { mode: 'Enforced', restrictLimits: true, protections: [], maxMemoryBytes: 1024 ** 2 };
  const saved = vi.fn();
  server.use(
    http.get(security, () => HttpResponse.json({ revision: 1, canManage: true, policy })),
    http.put(security, async ({ request }) => {
      const body = (await request.json()) as { policy: typeof policy; revision: number };
      saved(body);
      return HttpResponse.json({ revision: 2, canManage: true, policy: body.policy });
    }),
    http.get(security + '/overrides', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ items: [], unevaluated: 0 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const { user, queryClient } = renderCitadel(<PlatformSecurityTab platform={platform} />);
  const protectionsKey = (id: string) => ['getWorkloadProtections', { id, kind: 'Stack', resourceId: 's' }];
  for (const id of [platform.id, 'other']) queryClient.setQueryData(protectionsKey(id), { data: { policy } });
  const memory = await screen.findByLabelText('Maximum memory (MiB)');
  expect(memory).not.toHaveAttribute('aria-invalid');
  await user.click(screen.getByRole('combobox', { name: 'Policy mode' }));
  await user.click(screen.getByRole('option', { name: /^Disabled/ }));
  const save = screen.getByRole('button', { name: 'Save protections' });
  expect(save).toBeEnabled();
  await user.click(save);
  await vi.waitFor(() => expect(saved).toHaveBeenCalledWith({ revision: 1, policy: { ...policy, mode: 'Disabled' } }));
  await waitFor(() => expect(queryClient.getQueryState(protectionsKey(platform.id))?.isInvalidated).toBe(true));
  expect(queryClient.getQueryState(protectionsKey('other'))?.isInvalidated).toBe(false);
  await user.clear(memory);
  await user.type(memory, '2');
  expect(memory).toHaveAccessibleDescription('Use at least 6 MiB.');
  expect(save).toBeDisabled();
});

it('shows stale package data for a disconnected Swarm node', async () => {
  const platform = {
    id: 'swarm-1',
    status: 'Online',
    platformDescriptor: { $type: 'DockerSwarm' },
  } as PlatformView;
  const base = 'http://localhost/api/v1/platforms/:id';
  const queriedAt = new Date().toISOString();
  const observation = { total: 0, checking: false, unavailable: false, queriedAt, refreshedAt: queriedAt };
  server.use(
    http.get(base + '/security', () =>
      HttpResponse.json({
        revision: 1,
        canManage: false,
        policy: { mode: 'Enforced', restrictLimits: false, protections: [] },
      }),
    ),
    http.get(base + '/security/findings', () => HttpResponse.json({ items: [], unevaluated: 0 })),
    http.get(base + '/node-agent-coverage', () =>
      HttpResponse.json({
        nodes: [
          {
            dockerNodeId: 'node-1',
            hostname: 'worker-1',
            dockerReachable: false,
            compatible: true,
            hostUpdates: observation,
          },
        ],
      }),
    ),
    http.get(base + '/security/hostUpdates', () => HttpResponse.json({ ...observation, packages: [] })),
  );
  const { user } = renderCitadel(<PlatformSecurityTab platform={platform} />);
  expect(await screen.findByText('Update status incomplete · 0/1 nodes checked')).toBeVisible();
  await user.click(screen.getByRole('button', { name: /worker-1/ }));
  expect(await screen.findByText(/Last successful check/)).toBeVisible();
  expect(screen.getAllByText('Last known')).toHaveLength(2);
  expect(screen.queryByText('Up to date')).toBeNull();
});

it.each([true, false])('edits or resets a pinned workload rule according to Team access (%s)', async (canEdit) => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  const base = { mode: 'Evaluate', protections: ['EngineControlMount'], restrictLimits: false };
  const lastWrite = vi.fn();
  server.use(
    http.get(security + '/overrides', () =>
      HttpResponse.json({ canEdit, items: [{ kind: 'Stack', id: 'w', name: 'Discovery', count: 1 }] }),
    ),
    http.get(security + '/workloads/Stack/w/overrides', () =>
      HttpResponse.json({
        revision: 2,
        canEdit,
        canReset: true,
        platform: base,
        policy: { ...base, protections: [...base.protections, 'HostDevices'] },
        overrides: { protections: { HostDevices: 'On' } },
      }),
    ),
    http.put(security + '/workloads/Stack/w/overrides', async ({ request }) => {
      lastWrite(await request.json());
      return HttpResponse.json({ detail: 'Policy changed' }, { status: 409 });
    }),
  );
  const { user } = renderCitadel(<WorkloadOverridesSection platformId="p" swarm={false} />);
  const edit = await screen.findByRole('button', { name: 'Edit overrides for Discovery' });
  const badge = screen.queryByLabelText('Requires a Team license');
  if (canEdit) {
    expect(badge).not.toBeInTheDocument();
  } else {
    expect(badge).toBeVisible();
    expect(screen.getByRole('button', { name: 'Add override' })).toBeDisabled();
  }
  await user.click(edit);
  const dialog = within(screen.getByRole('dialog'));
  const group = within(await dialog.findByRole('radiogroup', { name: 'Block host devices' }));
  expect(dialog.getByText('Locked')).toBeVisible();
  expect(dialog.getByText(/including any added later/)).toBeVisible();
  expect(group.getByRole('radio', { name: 'On' })).toBeChecked();
  const save = dialog.getByRole('button', { name: 'Save overrides' });
  expect(save).toBeDisabled();
  if (canEdit) {
    group.getByRole('radio', { name: 'On' }).focus();
    await user.keyboard('{ArrowRight>}');
    await waitFor(() => expect(group.getByRole('radio', { name: 'Off' })).toHaveFocus());
    await user.keyboard('{/ArrowRight}');
    expect(group.getByRole('radio', { name: 'Off' })).toBeChecked();
  } else {
    expect(group.queryByRole('radio', { name: 'Off' })).toBeNull();
    await user.click(dialog.getByRole('button', { name: 'Reset all to inherited' }));
  }
  expect(save).toBeDisabled();
  expect(lastWrite).not.toHaveBeenCalled();
  await user.type(dialog.getByLabelText('Reason (required)'), 'Needs a host device');
  await user.click(save);
  expect(await dialog.findByRole('button', { name: 'Reload current policy' })).toBeVisible();
  expect(lastWrite).toHaveBeenCalledWith({
    revision: 2,
    reason: 'Needs a host device',
    overrides: canEdit ? { protections: { HostDevices: 'Off' } } : {},
  });
  expect(dialog.getByLabelText('Reason (required)')).toHaveValue('Needs a host device');
});

it('refreshes clean override drafts and preserves dirty edits when the policy changes', async () => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  const base = { mode: 'Evaluate', protections: [], restrictLimits: false };
  const key = ['getWorkloadOverrides', { id: 'p', resourceId: 'w', kind: 'Stack' }];
  const snapshots = (revision: number) => ({
    revision,
    canEdit: true,
    canReset: true,
    platform: base,
    policy: base,
    overrides: { protections: revision === 2 ? { HostDevices: 'On' } : {} },
  });
  let revision = 2;
  const writes: number[] = [];
  server.use(
    http.get(security + '/overrides', () =>
      HttpResponse.json({ canEdit: true, items: [{ kind: 'Stack', id: 'w', name: 'Discovery', count: 1 }] }),
    ),
    http.get(security + '/workloads/Stack/w/overrides', () => HttpResponse.json(snapshots(revision))),
    http.put(security + '/workloads/Stack/w/overrides', async ({ request }) => {
      const body = (await request.json()) as { revision: number };
      writes.push(body.revision);
      revision++;
      return new HttpResponse(null, { status: 204 });
    }),
  );
  const { user, queryClient } = renderCitadel(<WorkloadOverridesSection platformId="p" swarm={false} />);
  const open = async () => user.click(await screen.findByRole('button', { name: 'Edit overrides for Discovery' }));
  const rule = async (label: string) => within(await screen.findByRole('radiogroup', { name: label }));
  const save = () => screen.getByRole('button', { name: 'Save overrides' });
  await open();
  await user.click((await rule('Require a non-root user')).getByRole('radio', { name: 'On' }));
  await user.click(save());
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(queryClient.getQueryData(key)).toBeUndefined();
  // Another observer may have populated the cache before this editor opens.
  queryClient.setQueryData(key, { data: snapshots(2) });
  await open();
  const devices = await rule('Block host devices');
  await act(async () => {
    await queryClient.refetchQueries({ queryKey: key });
  });
  await waitFor(() => expect(devices.getByRole('radio', { name: 'Inherit' })).toBeChecked());
  await user.click(devices.getByRole('radio', { name: 'On' }));
  await user.click(save());
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(writes).toEqual([2, 3]);

  await open();
  const nonRoot = await rule('Require a non-root user');
  await user.click(nonRoot.getByRole('radio', { name: 'On' }));
  revision++;
  await act(async () => {
    await queryClient.refetchQueries({ queryKey: key });
  });
  expect(await screen.findByRole('alert')).toHaveTextContent('policy changed');
  expect(nonRoot.getByRole('radio', { name: 'On' })).toBeChecked();
  expect(save()).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Reload current policy' }));
  await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  expect((await rule('Require a non-root user')).getByRole('radio', { name: 'Inherit' })).toBeChecked();
});

it('counts workloads with policy findings for the Security tab', async () => {
  const finding = { resourceType: 'Deployment', name: 'web', revision: 1, evaluatedAt: '2026-01-01T00:00:00Z' };
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/security', () =>
      HttpResponse.json({ revision: 1, policy: { mode: 'Enforced', protections: [] } }),
    ),
    http.get('http://localhost/api/v1/platforms/:id/security/findings', () =>
      HttpResponse.json({
        affected: 3,
        items: [
          { ...finding, resourceId: 'a', reasons: ['Privileged mode is enabled.'] },
          { ...finding, resourceId: 'b', reasons: ['Privileged mode is enabled.'] },
        ],
        unevaluated: 0,
        truncated: false,
      }),
    ),
  );
  renderCitadel(<PlatformSecurityCount resource={{ id: 'docker-1' } as PlatformView} />);
  expect(await screen.findByText('3')).toHaveTextContent('3 workloads with recorded policy findings');
});

it('skips findings when disabled and hides cached results only after saving the change', async () => {
  const security = 'http://localhost/api/v1/platforms/p/security';
  const platform = { id: 'p', status: 'Online' } as PlatformView;
  const policy = { mode: 'Disabled', restrictLimits: false, protections: [] };
  const findings = vi.fn(() =>
    HttpResponse.json({
      affected: 2,
      items: [
        {
          resourceType: 'Stack',
          resourceId: 'old',
          name: 'Previous operation',
          reasons: ['Old finding'],
          revision: 2,
          evaluatedAt: '2026-12-01T10:00:00Z',
        },
      ],
      runtime: {
        total: 1,
        drafts: 0,
        complete: 1,
        deviations: 1,
        items: [
          {
            resourceId: 'web',
            resourceType: 'Stack',
            name: 'Web stack',
            state: 'Current',
            findings: ['Runtime finding'],
          },
        ],
      },
    }),
  );
  server.use(
    http.get(security, () => HttpResponse.json({ revision: 1, canManage: true, policy })),
    http.put(security, async ({ request }) => {
      const body = (await request.json()) as { policy: typeof policy; revision: number };
      return HttpResponse.json({ revision: body.revision + 1, canManage: true, policy: body.policy });
    }),
    http.get(security + '/overrides', () => HttpResponse.json({ items: [] })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
    http.get(security + '/findings', findings),
  );
  const { user, queryClient } = renderCitadel(
    <>
      <PlatformSecurityCount resource={platform} />
      <PlatformSecurityTab platform={platform} />
    </>,
  );
  const mode = await screen.findByRole('combobox', { name: 'Policy mode' });
  const badge = () => screen.queryByText(/workloads with recorded policy findings/);
  const expectHidden = () => {
    expect(badge()).toBeNull();
    expect(screen.queryByText('Policy findings')).toBeNull();
    expect(screen.queryByText('Web stack')).toBeNull();
    expect(screen.queryByText('Previous operation')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Run now' })).toBeNull();
    expect(screen.getByText('Host updates')).toBeVisible();
  };
  expectHidden();
  expect(screen.getByRole('button', { name: /Host access/ })).toHaveTextContent('1 of 5 selected');
  expect(findings).not.toHaveBeenCalled();
  await user.click(mode);
  await user.click(screen.getByRole('option', { name: /^Evaluate/ }));
  expect(findings).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Save protections' }));
  expect(await screen.findByText('Web stack')).toBeVisible();
  expect(screen.getByText('Previous operation')).toBeVisible();
  expect(badge()).toBeInTheDocument();
  expect(findings).toHaveBeenCalledOnce();
  await user.click(mode);
  await user.click(screen.getByRole('option', { name: /^Disabled/ }));
  expect(badge()).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Save protections' }));
  await waitFor(expectHidden);
  await queryClient.invalidateQueries({ queryKey: ['getPlatformFindings', { id: 'p' }] });
  expect(findings).toHaveBeenCalledOnce();
});

it('shows which policy was checked and labels capped results', async () => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  server.use(
    http.get(security, () =>
      HttpResponse.json({ revision: 1, canManage: false, policy: { mode: 'Evaluate', protections: [] } }),
    ),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
    http.get(security + '/findings', () =>
      HttpResponse.json({
        items: [
          {
            resourceId: 'stack',
            resourceType: 'Stack',
            name: 'API and worker',
            revision: 0,
            mixedRevisions: true,
            evaluatedAt: '2026-12-01T10:00:00Z',
            reasons: ['API finding', 'Worker finding'],
          },
          {
            resourceId: 'old-stack',
            resourceType: 'Stack',
            name: 'Old stack',
            revision: 0,
            mixedRevisions: false,
            evaluatedAt: '2026-11-30T10:00:00Z',
            reasons: Array.from({ length: 64 }, (_, index) => `Recorded finding ${index + 1}`),
          },
        ],
        unevaluated: 1,
      }),
    ),
  );
  const { user } = renderCitadel(
    <PlatformSecurityTab platform={{ id: 'docker-1', status: 'Online' } as PlatformView} />,
  );
  expect(await screen.findByText('Some findings come from earlier policy revisions')).toBeVisible();
  expect(screen.getByText('2 findings')).toBeVisible();
  expect(screen.queryByText('API finding')).toBeNull();
  const details = screen.getByRole('button', { name: 'Policy findings for API and worker' });
  await user.click(details);
  expect(details).toHaveAttribute('aria-expanded', 'true');
  expect(screen.getByText('API finding')).toBeVisible();
  expect(screen.getByText('Worker finding')).toBeVisible();
  expect(screen.getByRole('link', { name: 'Open workload API and worker' })).toHaveAttribute(
    'href',
    '/stacks/edit/stack',
  );
  await user.click(details);
  expect(screen.queryByText('API finding')).toBeNull();
  expect(screen.getAllByText('Latest check', { exact: false })).toHaveLength(2);
  expect(screen.getByText('Checked under policy revision 0. Current revision is 1.')).toBeVisible();
  expect(screen.getByText('64 findings shown (reporting limit)')).toBeVisible();
  expect(screen.getByText(/1 workload has no complete check under the current policy/)).toBeVisible();
  expect(screen.getByText('2 workloads · Current mode is Evaluate')).toBeVisible();
  const workload = screen.getByRole('link', { name: 'API and worker' });
  expect(workload).toHaveAttribute('href', '/stacks/edit/stack');
  expect(workload).toHaveClass('table-link');
  expect(workload).not.toHaveClass('text-primary');
  expect(workload.parentElement?.querySelector('svg.lucide-layers')).not.toBeNull();
  const guide = screen.getByRole('link', { name: /Platform security guide/ });
  expect(guide).not.toHaveClass('text-primary');
});

it('summarizes a complete clean check and keeps scan scope and actions visible', () => {
  const runtime = {
    total: 6,
    drafts: 0,
    complete: 6,
    deviations: 0,
    items: [],
    unmanaged: 1,
    running: false,
    queued: false,
    truncated: false,
    latest: new Date(Date.now() - 180_000).toISOString(),
    nextAt: new Date(Date.now() + 720_000).toISOString(),
  };
  const props = { runtime, issues: [], operations: [], revision: 1, platformId: 'p', online: true, canCheck: true };
  const { rerender } = renderCitadel(<RuntimeFindings {...props} />);
  expect(screen.getByText('No findings across 6 managed workloads')).toBeVisible();
  expect(screen.queryByText(/current findings|awaiting verification|No recorded findings/)).toBeNull();
  expect(screen.getByText(/Last completed check/).querySelector('time')).toHaveAttribute('datetime', runtime.latest);
  expect(screen.getByRole('link', { name: '1 unmanaged container outside scan scope' })).toHaveAttribute(
    'href',
    '/platforms/p/containers?unmanaged=true',
  );
  expect(screen.getByText(/Next run in/)).toBeVisible();
  expect(screen.getByRole('button', { name: 'Run now' })).toBeEnabled();

  rerender(<RuntimeFindings {...props} runtime={{ ...runtime, running: true }} />);
  expect(screen.getByText('Check in progress')).toBeVisible();
  expect(screen.queryByText(/No findings/)).toBeNull();

  rerender(<RuntimeFindings {...props} runtime={{ ...runtime, complete: 5 }} />);
  expect(screen.getByText('1 awaiting verification')).toBeVisible();
  expect(screen.queryByText(/No findings/)).toBeNull();

  rerender(<RuntimeFindings {...props} online={false} />);
  expect(screen.getByText('Waiting for the platform')).toBeVisible();
  expect(screen.queryByText(/No findings/)).toBeNull();

  rerender(
    <RuntimeFindings {...props} runtime={{ ...runtime, truncated: true, coverageValidUntil: runtime.latest }} />,
  );
  expect(screen.getByText(/Some observations have expired/)).toBeVisible();
  expect(screen.queryByText(/No findings/)).toBeNull();
});

it('lists workload findings and failed verifications while counting clean checks in coverage', async () => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  const row = { resourceType: 'Deployment', state: 'Current', findings: [] };
  server.use(
    http.get(security, () =>
      HttpResponse.json({ revision: 1, canManage: false, policy: { mode: 'Evaluate', protections: [] } }),
    ),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
    http.get(security + '/findings', () =>
      HttpResponse.json({
        items: [
          {
            resourceId: 'operation',
            resourceType: 'Deployment',
            name: 'Operation rejected',
            revision: 1,
            evaluatedAt: '2026-12-01T10:00:00Z',
            reasons: ['Proposed configuration violated the policy.'],
          },
        ],
        runtime: {
          total: 5,
          drafts: 0,
          complete: 3,
          deviations: 1,
          items: [
            {
              ...row,
              resourceId: 'runtime',
              name: 'Runtime finding',
              findings: [
                'No-new-privileges is off. Enable Prevent privilege escalation under Config → Security, then redeploy.',
              ],
            },
            { ...row, resourceId: 'operation', name: 'Operation rejected' },
            { ...row, resourceId: 'clean', name: 'Clean workload' },
            { ...row, resourceId: 'pending', name: 'Pending workload', state: 'Pending' },
            { ...row, resourceId: 'unverified', name: 'Failed check', state: 'Unverified' },
          ],
        },
      }),
    ),
  );
  const { user } = renderCitadel(<PlatformSecurityTab platform={{ id: 'p', status: 'Online' } as PlatformView} />);
  expect(await screen.findByText('Checked 3 of 5 deployed managed workloads.')).toBeVisible();
  expect(screen.getByText('1 workload with current findings')).toBeVisible();
  expect(screen.getByText('2 awaiting verification')).toBeVisible();
  expect(screen.getByRole('link', { name: 'Runtime finding' })).toHaveAttribute('href', '/deployments/edit/runtime');
  await user.click(screen.getByRole('button', { name: 'Policy findings for Runtime finding' }));
  expect(screen.getByRole('link', { name: 'Open security settings Runtime finding' })).toHaveAttribute(
    'href',
    '/deployments/edit/runtime?section=security#config',
  );
  expect(screen.queryByText('Redeploy to apply these changes.')).not.toBeInTheDocument();
  expect(screen.getByText('Config → Advanced → Security')).toBeVisible();
  expect(screen.getByRole('link', { name: 'Failed check' })).toBeVisible();
  expect(screen.queryByRole('link', { name: 'Clean workload' })).toBeNull();
  expect(screen.queryByRole('link', { name: 'Pending workload' })).toBeNull();
  expect(screen.queryByText('No deviations')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Policy findings for Operation rejected' }));
  expect(screen.getByText('Proposed configuration violated the policy.')).toBeVisible();
});

it('queues a runtime check on request and disables Run now while the platform is checking', async () => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  let running = false;
  const post = vi.fn(() => {
    running = true;
    return new HttpResponse(null, { status: 202 });
  });
  server.use(
    http.get(security, () =>
      HttpResponse.json({ revision: 1, canManage: true, policy: { mode: 'Evaluate', protections: [] } }),
    ),
    http.get(security + '/findings', () =>
      HttpResponse.json({
        affected: 0,
        items: [],
        unevaluated: 0,
        runtime: {
          total: 2,
          drafts: 1,
          complete: 0,
          deviations: 0,
          running,
          queued: false,
          items: [
            {
              resourceId: 'stack',
              resourceType: 'Stack',
              name: 'API stack',
              state: 'Unverified',
              template: true,
              findings: ['Previously observed finding'],
              attemptIssue: 'Service worker: The expected runtime was not found.',
            },
          ],
          nextAt: new Date(Date.now() + 600000).toISOString(),
        },
      }),
    ),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
    http.get(security + '/overrides', () => HttpResponse.json({ items: [] })),
    http.post(security + '/scan', post),
  );
  const { user, queryClient } = renderCitadel(
    <PlatformSecurityTab platform={{ id: 'p', status: 'Online' } as PlatformView} />,
  );
  const button = await screen.findByRole('button', { name: 'Run now' });
  expect(button).toBeEnabled();
  expect(screen.getByRole('button', { name: 'Check again' })).toBeEnabled();
  expect(post).not.toHaveBeenCalled();
  expect(await screen.findByText('Checked 0 of 1 deployed managed workloads.')).toBeVisible();
  expect(screen.getByText('Unverified')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Policy findings for API stack' }));
  expect(screen.getByText(/Service worker: The expected runtime was not found/)).toBeVisible();
  expect(screen.getByText('Previously observed findings')).toBeVisible();
  expect(screen.getByText('Previously observed finding')).toBeVisible();
  await user.click(button);
  await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
  await queryClient.invalidateQueries({ queryKey: ['getPlatformFindings', { id: 'p' }] });
  expect(await screen.findByText('Check in progress')).toBeVisible();
  expect(button).toBeDisabled();
});

it('shows only additional operation findings for current services without refetching', async () => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  const stack = { resourceId: 'app', resourceType: 'Stack', name: 'Counter stack' };
  const nnp =
    'counter — No-new-privileges is off. For a Standalone Stack, add no-new-privileges to the service’s security_opt list and redeploy.';
  const cgroup =
    'counter — This container shares its cgroup namespace with the host. For a Standalone Stack, set cgroup: private on the service and redeploy.';
  const read = vi.fn(() =>
    HttpResponse.json({
      items: [
        {
          ...stack,
          revision: 1,
          evaluatedAt: '2026-12-01T10:00:00Z',
          reasons: [
            nnp,
            'Service redis: Check the proposed CPU limit.',
            'Service redis: security_opt: this service lacks no-new-privileges. Add "no-new-privileges:true" to its security_opt list.',
            'Service counter: security_opt: Docker stack deploy cannot enforce no-new-privileges for a Swarm Stack.',
          ],
        },
      ],
      runtime: {
        total: 1,
        drafts: 0,
        complete: 1,
        deviations: 1,
        items: [{ ...stack, state: 'Current', findings: [nnp, cgroup] }],
      },
    }),
  );
  server.use(
    http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get(security, () =>
      HttpResponse.json({ revision: 2, canManage: false, policy: { mode: 'Evaluate', protections: [] } }),
    ),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
    http.get(security + '/findings', read),
  );
  const { user } = renderCitadel(<PlatformSecurityTab platform={{ id: 'p', status: 'Online' } as PlatformView} />);
  await user.click(await screen.findByRole('button', { name: 'Policy findings for Counter stack' }));
  expect(screen.getAllByText('2 findings').filter((el) => !el.closest('details'))).toHaveLength(1);
  expect(screen.getByText('No-new-privileges is disabled.')).toBeVisible();
  expect(screen.getByText('Cgroup namespace is shared with the host.')).toBeVisible();
  expect(screen.getByText('no-new-privileges:true').tagName).toBe('CODE');
  expect(screen.getByText('cgroup: private').tagName).toBe('CODE');
  expect(screen.queryByText('Redeploy to apply these changes.')).not.toBeInTheDocument();
  expect(screen.getByRole('link', { name: 'Open workload Counter stack' })).toHaveAttribute('href', '/stacks/edit/app');
  const history = screen.getByText('Last operation check');
  expect(screen.getByText('Check the proposed CPU limit.')).not.toBeVisible();
  await user.click(history);
  expect(screen.getByText('Check the proposed CPU limit.')).toBeVisible();
  expect(screen.queryByText('No-new-privileges is off.')).toBeNull();
  expect(screen.getByText('security_opt: this service lacks no-new-privileges.')).toBeVisible();
  expect(
    screen.getByText('security_opt: Docker stack deploy cannot enforce no-new-privileges for a Swarm Stack.'),
  ).toBeVisible();
  expect(screen.getByText(/Checked under policy revision 1/)).toBeVisible();
  await user.click(history);
  expect(screen.getByText('Check the proposed CPU limit.')).not.toBeVisible();
  expect(read).toHaveBeenCalledOnce();
});

it.each(['Current', 'Stale', 'Unverified'])(
  'compares the two Counter checks only with a current runtime observation (%s)',
  async (state) => {
    const security = 'http://localhost/api/v1/platforms/:id/security';
    const stack = { resourceId: 'counter', resourceType: 'Stack', name: 'Counter stack' };
    const reasons = [
      'Service counter: cgroup: Citadel could not verify a private namespace for this service. Set `cgroup: private` in the Compose service definition.',
      'Service counter: security_opt: this service lacks no-new-privileges. Add "no-new-privileges:true" to its security_opt list.',
    ];
    const findings = [
      'counter — No-new-privileges is off. For a Standalone Stack, add no-new-privileges to the service’s security_opt list and redeploy.',
      'counter — This container shares its cgroup namespace with the host. For a Standalone Stack, set cgroup: private on the service and redeploy.',
    ];
    server.use(
      http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
      http.get(security, () =>
        HttpResponse.json({ revision: 2, canManage: false, policy: { mode: 'Evaluate', protections: [] } }),
      ),
      http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
      http.get(security + '/findings', () =>
        HttpResponse.json({
          items: [{ ...stack, reasons, revision: 2, evaluatedAt: '2026-12-01T10:00:00Z' }],
          runtime: {
            total: 1,
            drafts: 0,
            complete: 1,
            deviations: 1,
            items: [
              {
                ...stack,
                findings,
                state: state === 'Unverified' ? state : 'Current',
                validUntil: state === 'Stale' ? new Date(Date.now() - 60000).toISOString() : null,
              },
            ],
          },
        }),
      ),
    );
    const { user } = renderCitadel(<PlatformSecurityTab platform={{ id: 'p', status: 'Online' } as PlatformView} />);
    await user.click(await screen.findByRole('button', { name: 'Policy findings for Counter stack' }));
    expect(screen.getByText('No-new-privileges is disabled.')).toBeVisible();
    expect(screen.getByText('Cgroup namespace is shared with the host.')).toBeVisible();
    expect(screen.queryByText('Redeploy to apply these changes.')).not.toBeInTheDocument();
    if (state === 'Current') {
      expect(screen.queryByText('Last operation check')).toBeNull();
      expect(screen.getByText('counter')).toBeVisible();
      expect(screen.getByText('2 findings')).toBeVisible();
    } else {
      await user.click(screen.getByText('Last operation check'));
      expect(screen.getByText('cgroup: Citadel could not verify a private namespace for this service.')).toBeVisible();
      expect(screen.getByText('security_opt: this service lacks no-new-privileges.')).toBeVisible();
    }
  },
);

it('shows the local socket under Host & daemon and keeps the Direct connection separate', async () => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  server.use(
    http.get(security, () => HttpResponse.json({ policy: { mode: 'Disabled', protections: [] } })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const platform = { id: 'docker-1', status: 'Online', connectorType: 'Local' } as PlatformView;
  const { rerender } = renderCitadel(<PlatformSecurityTab platform={platform} />);
  const host = within(screen.getByRole('heading', { name: 'Host & daemon' }).closest('section')!);
  expect(host.getByText('Connection').nextElementSibling).toHaveTextContent('Unix socket');
  expect(screen.queryByText('Local connection')).not.toBeInTheDocument();
  expect(screen.queryByText('Key exchange')).not.toBeInTheDocument();

  const direct = { ...platform, connectorType: PlatformConnectorType.Agent, address: 'https://example.test' };
  rerender(<PlatformSecurityTab platform={direct} />);
  expect(await screen.findByRole('heading', { name: 'Direct Agent connection' })).toBeVisible();
  expect(screen.queryByText('Unix socket')).not.toBeInTheDocument();

  rerender(<PlatformSecurityTab platform={{ ...platform, connectorType: PlatformConnectorType.EdgeAgent }} />);
  expect(
    screen
      .getAllByRole('heading', { name: /^(Host updates|Edge Agent connection|Host & daemon)$/ })
      .map((heading) => heading.textContent),
  ).toEqual(['Host updates', 'Edge Agent connection', 'Host & daemon']);
});

it('shows only the configured Direct scheme and keeps the negotiated key exchange unknown', () => {
  const platform = { connectorType: 'Agent', address: 'https://user:token@private.example:9000' } as PlatformView;
  const { rerender } = renderCitadel(<PlatformTransport platform={platform} />);
  expect(screen.getByText('Ed25519 + ML-DSA-44')).toBeVisible();
  expect(screen.getByText('Hybrid (PQC)').parentElement).toHaveTextContent('Configured');
  expect(screen.queryByText('Verified')).not.toBeInTheDocument();
  expect(screen.getByText('HTTPS')).toBeVisible();
  expect(screen.getByText('Unknown')).toBeVisible();
  expect(screen.queryByText(/private\.example/)).not.toBeInTheDocument();
  rerender(<PlatformTransport platform={{ ...platform, address: 'http://example.test' }} />);
  expect(screen.getByText('HTTP')).toBeVisible();
  expect(screen.getByText(/do not encrypt/)).toBeVisible();
  rerender(<PlatformTransport platform={{ ...platform, connectorType: PlatformConnectorType.Unknown }} />);
  expect(screen.getByText('Unknown')).toBeVisible();
  expect(screen.queryByText('Unix socket')).not.toBeInTheDocument();
});

it.each([PlatformStatus.Maintenance, PlatformStatus.Disabled])(
  'distinguishes %s from an offline Edge Agent',
  (status) => {
    renderCitadel(
      <PlatformTransport platform={{ id: 'edge-test', connectorType: 'EdgeAgent', status } as PlatformView} />,
    );
    expect(screen.getByText(/Monitoring is paused/)).toBeVisible();
    expect(screen.queryByText(/platform is offline/i)).not.toBeInTheDocument();
  },
);

it('drops Edge session evidence offline and refetches the replacement session', async () => {
  const platform = { id: 'edge-test', connectorType: 'EdgeAgent', status: 'Online' } as PlatformView;
  const fake = new FakeRealtimeConnection();
  function LiveTransport() {
    const { platform: current } = usePlatformGroup(platform.id);
    return current ? <PlatformTransport platform={current} /> : null;
  }
  const path = 'http://localhost/api/v1/platforms/edge-test/security';
  const connectedAt = '2026-12-20T12:00:00Z';
  let keyExchange = 'X25519';
  server.use(
    http.get('http://localhost/api/v1/platforms/edge-test', () => HttpResponse.json(platform)),
    http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get(path, () =>
      HttpResponse.json({
        edgeConnection: {
          connectedAt,
          protocolVersion: 3,
          transport: { kind: 'Tls', version: 'TLS 1.3', keyExchange },
        },
      }),
    ),
  );
  renderCitadel(<LiveTransport />, {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  expect(await screen.findByText('X25519')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Refresh Edge connection' })).not.toBeInTheDocument();
  expect(screen.queryByText(/Snapshot from/)).not.toBeInTheDocument();
  expect(screen.getByText('Authenticated since')).toBeVisible();
  expect(screen.getByText('Hybrid (PQC)').parentElement).toHaveTextContent('Verified');
  expect(screen.getByText('Ed25519 + ML-DSA-44')).toBeVisible();
  expect(screen.getByText('v3')).toBeVisible();
  expect(screen.getByText('Classical key exchange')).toBeVisible();
  keyExchange = 'X25519MLKEM768';
  act(() => fake.reconnecting());
  expect(screen.queryByText('Verified')).not.toBeInTheDocument();
  expect(screen.queryByText('X25519')).not.toBeInTheDocument();
  act(() => fake.reconnected());
  expect(await screen.findByText('X25519MLKEM768')).toBeVisible();
  expect(screen.getByText('Hybrid key exchange')).toBeVisible();
  expect(screen.queryByText('Classical key exchange')).not.toBeInTheDocument();
  act(() => fake.emit('PlatformUpdated', { ...platform, status: PlatformStatus.Offline }));
  expect(screen.queryByText('X25519MLKEM768')).not.toBeInTheDocument();
  expect(screen.queryByText('Verified')).not.toBeInTheDocument();
  server.use(
    http.get(path, () =>
      HttpResponse.json({
        edgeConnection: { connectedAt, protocolVersion: 3, transport: { kind: 'ReverseProxy', httpsReported: true } },
      }),
    ),
  );
  act(() => fake.emit('PlatformUpdated', platform));
  expect((await screen.findByText('Proxy → Core')).nextElementSibling).toHaveTextContent('CleartextObserved');
  expect(screen.getByText('Agent → proxy').nextElementSibling).toHaveTextContent('HTTPSReported');
  expect(screen.getByText('TLS key exchange').nextElementSibling).toHaveTextContent('Unknown');
  expect(screen.getByText('Hybrid (PQC)').parentElement).toHaveTextContent('Verified');
  expect(screen.queryByText('X25519MLKEM768')).not.toBeInTheDocument();

  server.use(http.get(path, () => HttpResponse.json({ edgeConnection: null })));
  act(() => {
    fake.reconnecting();
    fake.reconnected();
  });
  expect(await screen.findByText(/No transport evidence/)).toBeVisible();
  expect(screen.queryByText('Cleartext')).not.toBeInTheDocument();
  expect(screen.queryByText('Verified')).not.toBeInTheDocument();
});

it('does not infer hybrid authentication from a session with an unrecognized protocol', async () => {
  server.use(
    http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('http://localhost/api/v1/platforms/unknown-edge/security', () =>
      HttpResponse.json({
        edgeConnection: { connectedAt: '2026-12-20T12:00:00Z', protocolVersion: 99, transport: { kind: 'Cleartext' } },
      }),
    ),
  );
  renderCitadel(
    <PlatformTransport
      platform={{ id: 'unknown-edge', connectorType: 'EdgeAgent', status: 'Online' } as PlatformView}
    />,
  );
  expect(await screen.findByText('Cleartext')).toBeVisible();
  expect(screen.getByText('v99')).toBeVisible();
  expect(screen.queryByText(/Verified|Hybrid|ML-DSA/)).not.toBeInTheDocument();
});

it('keeps a live security count when a slower Platform HTTP read returns', async () => {
  const fake = new FakeRealtimeConnection();
  const time = new Date().toISOString();
  const platform = (securityCount: number) => ({
    id: 'local',
    status: 'Online',
    platformDescriptor: {
      $type: 'Docker',
      hostUpdates: { checking: false, unavailable: false, total: 4, securityCount, queriedAt: time, refreshedAt: time },
    },
  });
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  const read = vi.fn(async () => {
    await pending;
    return HttpResponse.json(platform(0));
  });
  server.use(
    http.get('*/api/v1/platforms/local', read),
    http.get('*/api/v1/platforms/local/security', () => HttpResponse.json({ policy: { mode: 'Disabled' } })),
  );
  function Badge() {
    const { platform } = usePlatformGroup('local');
    return platform ? <PlatformSecurityCount resource={platform} /> : null;
  }
  const { queryClient } = renderCitadel(<Badge />, {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  act(() => fake.emit('PlatformUpdated', platform(2)));
  expect(await screen.findByText('2')).toHaveTextContent('2 pending host security updates');
  await act(async () => release());
  await waitFor(() => expect(queryClient.isFetching()).toBe(0));
  expect(screen.getByText('2')).toHaveTextContent('2 pending host security updates');
});

it('keeps fresh host security updates separate from the affected workload count', async () => {
  const now = new Date().toISOString();
  const report = { checking: false, unavailable: false, total: 41, securityCount: 1, queriedAt: now, refreshedAt: now };
  const platform = (update = {}) =>
    ({
      id: 'local',
      status: 'Online',
      platformDescriptor: { $type: 'Docker', hostUpdates: { ...report, ...update } },
    }) as PlatformView;
  server.use(
    http.get('*/api/v1/platforms/:id/security', () => HttpResponse.json({ revision: 1, policy: { mode: 'Enforced' } })),
    http.get('*/api/v1/platforms/:id/security/findings', () => HttpResponse.json({ affected: 3 })),
  );
  const { rerender } = renderCitadel(<PlatformSecurityCount resource={platform()} />);
  expect(await screen.findByText('3')).toHaveTextContent('3 workloads with recorded policy findings');
  expect(screen.getByText('1')).toHaveTextContent('1 pending host security update');
  for (const change of [
    { securityCount: 0 },
    { securityCount: null },
    { unavailable: true },
    { refreshedAt: '2020-01-01T00:00:00Z' },
  ]) {
    rerender(<PlatformSecurityCount resource={platform(change)} />);
    expect(screen.queryByText(/pending host security/)).toBeNull();
    expect(screen.getByText('3')).toBeVisible();
  }
});

it('counts fresh Swarm node security updates with workload policy disabled', async () => {
  const now = new Date().toISOString();
  const node = {
    dockerReachable: true,
    compatible: true,
    projectionStale: false,
    hostUpdates: { checking: false, unavailable: false, total: 41, securityCount: 2, queriedAt: now, refreshedAt: now },
  };
  const nodes = [
    node,
    node,
    { ...node, dockerReachable: false },
    { ...node, compatible: false },
    { ...node, projectionStale: true },
  ].map((n, i) => ({ ...n, dockerNodeId: String(i) }));
  server.use(
    http.get('*/api/v1/platforms/:id/security', () => HttpResponse.json({ policy: { mode: 'Disabled' } })),
    http.get('*/api/v1/platforms/:id/node-agent-coverage', () => HttpResponse.json({ nodes })),
  );
  const resource = { id: 'swarm', status: 'Online', platformDescriptor: { $type: 'DockerSwarm' } } as PlatformView;
  renderCitadel(<PlatformSecurityCount resource={resource} />);
  expect(await screen.findByText('4')).toHaveTextContent('4 pending host security updates');
});

it('keeps both manual checks disabled for Platform writers without security management', async () => {
  const path = 'http://localhost/api/v1/platforms/:id/security';
  server.use(
    http.get(path, () =>
      HttpResponse.json({
        revision: 1,
        canManage: false,
        policy: {
          mode: 'Enforced',
          restrictLimits: true,
          maxNanoCpus: 2e9,
          maxMemoryBytes: 512 * 1048576,
          protections: ['EngineControlMount', 'HostDevices'],
        },
      }),
    ),
    http.get(path + '/findings', () =>
      HttpResponse.json({
        items: [],
        runtime: {
          total: 0,
          drafts: 0,
          complete: 0,
          deviations: 0,
          running: false,
          queued: false,
          items: [],
        },
      }),
    ),
    http.get(path + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const { user } = renderCitadel(
    <PlatformSecurityTab
      platform={{ id: 'p', status: 'Online', connectorType: 'Local', capabilities: { canWrite: true } } as PlatformView}
    />,
  );
  await user.click(await screen.findByRole('button', { name: /Host access/ }));
  expect(
    screen
      .getAllByRole('heading', { level: 2 })
      .slice(0, 3)
      .map((heading) => heading.textContent),
  ).toEqual(['Policy findings', 'Host updates', 'Workload protections']);
  expect(screen.getByText('Enforced')).toBeVisible();
  expect(screen.getByText('Custom')).toBeVisible();
  expect(screen.getByText(/CPU 2 cores · Memory 512 MiB/)).toBeVisible();
  expect(within(screen.getByRole('group', { name: 'Host access' })).getByText('On')).toBeVisible();
  expect(screen.queryByRole('switch')).toBeNull();
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Save protections' })).toBeNull();
  for (const name of ['Run now', 'Check again']) {
    const button = screen.getByRole('button', { name });
    expect(button).toBeDisabled();
    await user.hover(button.parentElement!);
    expect(await screen.findByRole('tooltip')).toHaveTextContent(
      'Requires Platform Write and Manage Platform security.',
    );
    await user.unhover(button.parentElement!);
  }
});
