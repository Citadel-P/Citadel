import { screen, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { PlatformProtection, type PlatformView } from '@/api/generated/api.types';
import { LimitExceptions } from './limit-exceptions';
import {
  PlatformSecurityCount,
  PlatformSecurityTab,
  PlatformProtectionSummary,
  WorkloadProtectionsIndicator,
} from './platform-security';

vi.mock('@/features/platforms/hooks/useDockerDaemonGroup', () => ({ useDockerDaemonGroup: vi.fn() }));

it('shows only effective allowances to a workload reader and checks the edited limit against them', async () => {
  const platformId = '019fffff-0000-7000-8000-000000000001';
  const resourceId = '019fffff-0000-7000-8000-000000000002';
  const mib = 1024 * 1024;
  const platformRead = vi.fn(() => new HttpResponse(null, { status: 403 }));
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/security', platformRead),
    http.get('http://localhost/api/v1/platforms/:id/security/workloads/Deployment/:resourceId', () =>
      HttpResponse.json({
        policy: { mode: 'Enforced', restrictLimits: true, protections: [], maxMemoryBytes: 64 * mib },
        exceptions: [
          { id: 'active', metric: 'Memory', maximum: 128 * mib },
          { id: 'expired', metric: 'Memory', maximum: 512 * mib, expiresAt: '2020-01-01T00:00:00Z' },
        ],
      }),
    ),
  );
  const summary = (memoryMiB: number) => (
    <PlatformProtectionSummary
      kind="Deployment"
      platformId={platformId}
      resourceId={resourceId}
      limits={{ cpuCores: 0, memoryMiB }}
    />
  );
  const { rerender } = renderCitadel(summary(256));
  expect(await screen.findByText('Memory limit: choose a finite value of 128 MiB or less.')).toBeInTheDocument();
  expect(screen.queryByText(/^Platform protections/)).toBeNull();
  rerender(summary(128));
  expect(screen.queryByText(/choose a finite value/i)).toBeNull();
  expect(platformRead).not.toHaveBeenCalled();
});

it('shows the Platform protections inline before a workload exists on the Platform', async () => {
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/security', () =>
      HttpResponse.json({ revision: 1, canManage: false, policy: { mode: 'Evaluate', protections: [] } }),
    ),
  );
  renderCitadel(<PlatformProtectionSummary kind="Stack" platformId="docker-1" />);
  expect(await screen.findByText('Platform protections · Evaluate')).toBeInTheDocument();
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
        exceptions: [{ id: 'grant', metric: 'Memory', maximum: 1024 * 1048576, service: 'web' }],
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
  expect(within(card).getByText('Enforced')).toHaveClass('text-status-success');
  expect(within(card).getByRole('status')).toHaveTextContent('2 protections active · 1 approved exception');
  expect(within(card).getByText('Blocks operations that violate a protection.')).toBeVisible();
  const section = (name: string) => within(within(card).getByRole('region', { name })).getAllByRole('listitem');
  expect(section('Host access')).toHaveLength(1);
  expect(section('Container privileges')[0]).toHaveTextContent('Block privileged execution');
  expect(section('Resource limits')[0]).toHaveTextContent('Memory512 MiB per container');
  expect(section('Approved exceptions')[0]).toHaveTextContent('Memory up to 1024 MiB');
  expect(section('Approved exceptions')[0]).toHaveTextContent('Service web');
});

it.each(['Disabled', 'Evaluate'] as const)('shows effective workload protections in %s mode', async (mode) => {
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/security/workloads/Deployment/:resourceId', () =>
      HttpResponse.json({
        policy: {
          mode,
          restrictLimits: true,
          protections: [PlatformProtection.Privileged],
          maxMemoryBytes: 64 * 1048576,
        },
        exceptions: [],
      }),
    ),
  );
  const { user } = renderCitadel(<WorkloadProtectionsIndicator platformId="p" kind="Deployment" resourceId="d" />);
  await user.hover(await screen.findByRole('button', { name: `Platform protections: ${mode}` }));
  const card = within(await screen.findByRole('dialog', { name: 'Platform protections' }));
  if (mode === 'Disabled') {
    expect(card.getByRole('status')).toHaveTextContent('Built-in safeguards only');
    expect(card.getByText(/engine sockets and protected Citadel storage/)).toBeVisible();
    expect(card.queryByText('Block privileged execution')).toBeNull();
    expect(card.queryByText('64 MiB per container')).toBeNull();
  } else {
    expect(card.getByText(/Built-in safeguards can still block the operation/)).toBeVisible();
    expect(card.getByText('Block privileged execution')).toBeVisible();
    expect(card.getByText('64 MiB per container')).toBeVisible();
  }
});

it('shows HTTP failure details and removes cached security settings when access is revoked', async () => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  const unavailable = 'The saved workload checks could not be loaded.';
  server.use(
    http.get(security, () =>
      HttpResponse.json({ revision: 1, canManage: true, policy: { mode: 'Evaluate', protections: [] } }),
    ),
    http.get(security + '/exceptions', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ detail: unavailable }, { status: 503 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const { queryClient } = renderCitadel(
    <PlatformSecurityTab platform={{ id: 'docker-1', status: 'Online' } as PlatformView} canCheck={false} />,
  );
  expect(await screen.findByText(unavailable)).toBeVisible();
  expect(await screen.findByRole('button', { name: 'Add exception' })).toBeVisible();
  server.use(http.get(security, () => HttpResponse.json({ type: 'forbidden' }, { status: 403 })));
  await queryClient.invalidateQueries({ queryKey: ['getPlatformSecurity', { id: 'docker-1' }] });
  expect(await screen.findByText('You do not have permission to access this resource.')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Add exception' })).toBeNull();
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
    http.get(security + '/exceptions', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ items: [], unevaluated: 2 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const { user } = renderCitadel(<PlatformSecurityTab platform={platform} canCheck={false} />);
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
    http.get(security + '/exceptions', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ items: [], unevaluated: 0 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const { user } = renderCitadel(<PlatformSecurityTab platform={platform} canCheck={false} />);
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
    http.get(security + '/exceptions', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ items: [], unevaluated: 0 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const platform = { id: 'docker-1', status: 'Online', ...capacity } as PlatformView;
  const { user } = renderCitadel(<PlatformSecurityTab platform={platform} canCheck={false} />);
  await user.click(await screen.findByRole('switch', { name: 'Restrict resource limits' }));
  const input = screen.getByLabelText(label);
  await user.type(input, value);
  expect(input).toHaveAccessibleDescription(message);
  expect(screen.getByRole('button', { name: 'Save protections' })).toBeDisabled();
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
    http.get(security + '/exceptions', () => HttpResponse.json({ items: [] })),
    http.get(security + '/findings', () => HttpResponse.json({ items: [], unevaluated: 0 })),
    http.get(security + '/hostUpdates', () => HttpResponse.json(null)),
  );
  const { user } = renderCitadel(<PlatformSecurityTab platform={platform} canCheck={false} />);
  const memory = await screen.findByLabelText('Maximum memory (MiB)');
  expect(memory).not.toHaveAttribute('aria-invalid');
  await user.click(screen.getByRole('combobox', { name: 'Policy mode' }));
  await user.click(screen.getByRole('option', { name: /^Disabled/ }));
  const save = screen.getByRole('button', { name: 'Save protections' });
  expect(save).toBeEnabled();
  await user.click(save);
  await vi.waitFor(() => expect(saved).toHaveBeenCalledWith({ revision: 1, policy: { ...policy, mode: 'Disabled' } }));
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
  const { user } = renderCitadel(<PlatformSecurityTab platform={platform} canCheck={false} />);
  expect(await screen.findByText('Update status incomplete · 0/1 nodes checked')).toBeVisible();
  await user.click(screen.getByRole('button', { name: /worker-1/ }));
  expect(await screen.findByText(/Last successful check/)).toBeVisible();
  expect(screen.getAllByText('Last known')).toHaveLength(2);
  expect(screen.queryByText('Up to date')).toBeNull();
});

it('lists active workloads and manages the selected workload inside a dialog', async () => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  let revoked = false;
  const grant = {
    id: 'grant',
    metric: 'HostNetwork',
    access: 'Host networking',
    reason: 'LAN discovery',
    createdAt: new Date().toISOString(),
    creator: 'admin',
  };
  const listRead = vi.fn(() =>
    HttpResponse.json({
      items: revoked
        ? []
        : [
            { kind: 'Deployment', id: 'workload', name: 'Discovery' },
            { kind: 'Stack', id: 'old', name: 'Expired stack', expiresAt: '2020-01-01T00:00:00Z' },
          ],
    }),
  );
  const detailRead = vi.fn(() =>
    HttpResponse.json({ revision: 2, canDelegate: false, items: revoked ? [] : [grant], requests: [] }),
  );
  server.use(
    http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get(security + '/exceptions', listRead),
    http.get(security + '/workloads/Deployment/workload/exceptions', detailRead),
    http.delete(security + '/workloads/Deployment/workload/exceptions/grant', () => {
      revoked = true;
      return new HttpResponse(null, { status: 204 });
    }),
  );
  const { user } = renderCitadel(<LimitExceptions platformId="p1" swarm={false} />);
  const edit = await screen.findByRole('button', { name: 'Edit exceptions for Discovery' });
  expect(detailRead).not.toHaveBeenCalled();
  expect(screen.queryByText('Expired stack')).toBeNull();
  expect(screen.queryByText('Exception type')).toBeNull();
  await user.click(edit);
  const dialog = within(screen.getByRole('dialog'));
  expect(await dialog.findByRole('listitem')).toHaveTextContent('Host networking');
  await user.click(dialog.getByRole('button', { name: 'Revoke' }));
  expect(await dialog.findByText('No exceptions for this workload.')).toBeVisible();
  await user.click(dialog.getByRole('button', { name: 'Done' }));
  expect(await screen.findByText('No workloads have active exceptions.')).toBeVisible();
});

it('counts workloads with policy findings for the Security tab', async () => {
  const finding = { resourceType: 'Deployment', name: 'web', revision: 1, evaluatedAt: '2026-01-01T00:00:00Z' };
  server.use(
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
    <PlatformSecurityTab platform={{ id: 'docker-1', status: 'Online' } as PlatformView} canCheck={false} />,
  );
  expect(await screen.findByText('Some findings come from earlier policy revisions')).toBeVisible();
  expect(screen.getByText('2 findings')).toBeVisible();
  expect(screen.queryByText('API finding')).toBeNull();
  const details = screen.getByRole('button', { name: 'Policy findings for API and worker' });
  await user.click(details);
  expect(details).toHaveAttribute('aria-expanded', 'true');
  expect(screen.getByText('API finding')).toBeVisible();
  expect(screen.getByText('Worker finding')).toBeVisible();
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

it('queues a runtime check on request and disables Run now while the platform is checking', async () => {
  const security = 'http://localhost/api/v1/platforms/:id/security';
  let running = false;
  const post = vi.fn(() => {
    running = true;
    return new HttpResponse(null, { status: 202 });
  });
  server.use(
    http.get(security, () =>
      HttpResponse.json({ revision: 1, canManage: false, policy: { mode: 'Evaluate', protections: [] } }),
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
    http.post(security + '/scan', post),
  );
  const { user, queryClient } = renderCitadel(
    <PlatformSecurityTab platform={{ id: 'p', status: 'Online' } as PlatformView} canCheck />,
  );
  const button = await screen.findByRole('button', { name: 'Run now' });
  expect(post).not.toHaveBeenCalled();
  expect(await screen.findByText('Checked 0 of 1 deployed managed workloads.')).toBeVisible();
  expect(screen.getByText('Unverified')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Policy findings for API stack' }));
  expect(screen.getByText(/Service worker: The expected runtime was not found/)).toBeVisible();
  expect(screen.getByText('Previously observed finding')).toBeVisible();
  await user.click(button);
  await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
  await queryClient.invalidateQueries({ queryKey: ['getPlatformFindings', { id: 'p' }] });
  expect(await screen.findByText('Check in progress')).toBeVisible();
  expect(button).toBeDisabled();
});
