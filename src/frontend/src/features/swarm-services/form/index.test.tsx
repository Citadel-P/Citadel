import {
  AutoUpdateStatus,
  ManagedSwarmServiceView,
  PlatformStatus,
  ResourceControlState,
  SwarmServiceHealth,
  SwarmServiceOperationState,
  SwarmServiceOperationKind,
  SwarmServiceSynchronizationState,
  SchedulingMode,
} from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { server } from '@/test/server';
import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { Route, Routes } from 'react-router';
import { SwarmServiceFormComponents } from '.';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: () => null,
  MonacoToArrayEditor: () => null,
  MonacoDiff: () => null,
}));

vi.mock('@/features/swarm-resources/tasks/task-info/terminal', () => ({
  TaskTerminal: ({ task, toolbarStart }: { task: { name: string }; toolbarStart?: React.ReactNode }) => (
    <div>
      {toolbarStart}
      <span>Terminal connected to {task.name}</span>
    </div>
  ),
}));

describe('SwarmServiceFormComponents', () => {
  beforeEach(() => {
    server.use(
      http.get('http://localhost/api/v1/platforms/:platformId/containers', () =>
        HttpResponse.json({ containers: [], capabilities: {} }),
      ),
    );
  });

  it('shows pending changes and active Apply on the Service action', () => {
    const Actions = SwarmServiceFormComponents.EditForm!.Header.ActionButtons;
    const { rerender } = renderCitadel(<Actions resource={managedService()} />);
    const button = () => screen.getByRole('button', { name: 'Apply' });
    expect(button()).toHaveAttribute('data-variant', 'outline');
    rerender(<Actions resource={managedService({ hasPendingDesiredChanges: true })} />);
    expect(button()).toHaveAttribute('data-variant', 'default');
    rerender(
      <Actions
        resource={managedService({
          controlState: ResourceControlState.Processing,
          currentOperation: { kind: SwarmServiceOperationKind.Apply } as ManagedSwarmServiceView['currentOperation'],
        })}
      />,
    );
    expect(button()).toBeDisabled();
    expect(button()).toHaveAttribute('aria-busy', 'true');
  });

  it('opens Scale with the latest saved replicas and discards cancelled edits', async () => {
    const Actions = SwarmServiceFormComponents.EditForm!.Header.ActionButtons;
    const service = managedService();
    const { user, rerender } = renderCitadel(<Actions resource={service} />);
    const open = screen.getByRole('button', { name: 'Scale' });
    await user.click(open);
    const input = await screen.findByRole('spinbutton');
    await user.type(input, '0');
    expect(input).toHaveValue(10);
    await user.click(screen.getByRole('button', { name: 'Cancel' }));
    await user.click(open);
    expect(await screen.findByRole('spinbutton')).toHaveValue(1);
    await user.click(screen.getByRole('button', { name: 'Cancel' }));

    rerender(<Actions resource={{ ...service, spec: { ...service.spec, replicas: 0 } }} />);
    await user.click(open);
    expect(await screen.findByRole('spinbutton')).toHaveValue(0);
    rerender(<Actions resource={{ ...service, id: 'another-service' }} />);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('only accepts an explicit nonnegative integer for Scale, including zero', async () => {
    const Actions = SwarmServiceFormComponents.EditForm!.Header.ActionButtons;
    const { user } = renderCitadel(<Actions resource={managedService()} />);
    await user.click(screen.getByRole('button', { name: 'Scale' }));
    const dialog = within(await screen.findByRole('dialog'));
    const input = dialog.getByRole('spinbutton');
    const confirm = dialog.getByRole('button', { name: 'Scale' });
    for (const value of ['-1', '1.5', '2147483648']) {
      await user.clear(input);
      expect(confirm).toBeDisabled();
      await user.type(input, value);
      expect(confirm).toBeDisabled();
    }
    await user.clear(input);
    await user.type(input, '0');
    expect(confirm).toBeEnabled();
  });

  it('requires Write and Apply for Scale and disables confirmation when the Service becomes busy', async () => {
    const Actions = SwarmServiceFormComponents.EditForm!.Header.ActionButtons;
    const service = managedService();
    const readApply = { ...service, capabilities: { ...service.capabilities!, canWrite: false, canExecute: false } };
    const { user, rerender } = renderCitadel(<Actions resource={readApply} />);
    expect(screen.getByRole('button', { name: 'Apply' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Scale' })).toBeDisabled();
    rerender(<Actions resource={{ ...service, capabilities: { ...service.capabilities!, canApply: false } }} />);
    expect(screen.getByRole('button', { name: 'Scale' })).toBeDisabled();
    rerender(<Actions resource={service} />);
    await user.click(screen.getByRole('button', { name: 'Scale' }));
    const dialog = await screen.findByRole('dialog');
    const confirm = within(dialog).getByRole('button', { name: 'Scale' });
    expect(confirm).toBeEnabled();
    rerender(<Actions resource={readApply} />);
    expect(confirm).toBeDisabled();
    rerender(<Actions resource={{ ...service, controlState: ResourceControlState.Processing }} />);
    expect(confirm).toBeDisabled();
  });

  function serviceHeader(resource: ManagedSwarmServiceView) {
    const Actions = SwarmServiceFormComponents.EditForm!.Header.ActionButtons;
    const SubHeader = SwarmServiceFormComponents.EditForm!.SubHeader!;
    return (
      <>
        <Actions resource={resource} />
        <SubHeader resource={resource} />
      </>
    );
  }

  it('requires a credential before applying encrypted files without blocking existing tasks', async () => {
    server.use(
      http.get('*/api/v1/profile', () =>
        HttpResponse.json({ id: 'alice', authentication: { isSharedAccount: false } }),
      ),
    );
    const resource = managedService({ needsSopsCredential: true, hasPendingDesiredChanges: true });
    resource.capabilities!.canViewResourceBindings = true;
    const { rerender } = renderCitadel(serviceHeader(resource));
    const apply = () => screen.getByRole('button', { name: 'Apply' });
    expect(apply()).toBeDisabled();
    expect(apply()).not.toHaveClass('motion-safe:animate-pending-action');
    expect(screen.getByText('SOPS credential required')).toBeVisible();
    expect(await screen.findByRole('link', { name: 'Configure binding' })).toHaveAttribute('href', '/#bindings');
    expect(screen.getByRole('button', { name: 'Restart Tasks' })).toBeEnabled();
    rerender(serviceHeader({ ...resource, needsSopsCredential: false }));
    expect(apply()).toBeEnabled();
    expect(apply()).toHaveClass('motion-safe:animate-pending-action');
  });

  it('pulses for the first Apply and a corrected draft after Docker rejects creation', async () => {
    const draft = managedService({
      health: SwarmServiceHealth.Created,
      dockerServiceId: null,
      hasPendingDesiredChanges: true,
      synchronizationState: SwarmServiceSynchronizationState.NeverApplied,
    });
    const { user, rerender } = renderCitadel(serviceHeader(draft));
    const button = () => screen.getByRole('button', { name: 'Apply' });
    const pulse = 'motion-safe:animate-pending-action';
    expect(button()).toHaveClass(pulse);

    const corrected = managedService({
      ...draft,
      health: SwarmServiceHealth.Failed,
      synchronizationState: SwarmServiceSynchronizationState.DesiredChangesPending,
      spec: { ...draft.spec, environment: ['PORT=8086'] },
      currentOperation: {
        kind: SwarmServiceOperationKind.Apply,
        state: SwarmServiceOperationState.Rejected,
        resultMessage: 'The published port is in use.',
      } as ManagedSwarmServiceView['currentOperation'],
    });
    rerender(serviceHeader(corrected));
    expect(screen.getByText('The published port is in use.')).toBeVisible();
    expect(button()).toHaveClass(pulse);
    await user.hover(button());
    expect(await screen.findByRole('tooltip')).toHaveTextContent('Apply the saved configuration');
    await user.unhover(button());
    rerender(serviceHeader({ ...corrected, controlState: ResourceControlState.Processing }));
    expect(button()).toBeDisabled();
    expect(button()).not.toHaveClass(pulse);

    rerender(serviceHeader(managedService({ hasPendingDesiredChanges: false })));
    expect(button()).not.toHaveClass(pulse);
    expect(screen.queryByText('Changes not applied')).not.toBeInTheDocument();
  });

  it.each([
    [SwarmServiceOperationState.OutcomeUnknown, 'Service operation outcome unknown'],
    [SwarmServiceOperationState.OwnershipConflict, 'Service ownership conflict'],
  ])('does not suggest creating a Service while its state is %s', (state, title) => {
    const resource = managedService({
      dockerServiceId: null,
      health: SwarmServiceHealth.Unknown,
      hasPendingDesiredChanges: true,
      currentOperation: { state } as ManagedSwarmServiceView['currentOperation'],
    });
    renderCitadel(serviceHeader(resource));
    expect(screen.getByText(title)).toBeVisible();
    expect(screen.queryByText(/Select Apply to create/)).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Apply' })).not.toHaveClass('motion-safe:animate-pending-action');
  });

  it('keeps a runtime ownership conflict visible even without a failed operation', () => {
    const resource = managedService({
      synchronizationState: SwarmServiceSynchronizationState.OwnershipConflict,
      updateMessage: 'Update completed',
      hasPendingDesiredChanges: true,
    });
    renderCitadel(serviceHeader(resource));
    expect(screen.getByText('Service ownership conflict')).toBeVisible();
    expect(screen.queryByText(/service is currently healthy/)).not.toBeInTheDocument();
    expect(screen.queryByText('Update completed')).not.toBeInTheDocument();
    expect(screen.getByText(/review Activities before retrying/)).toBeVisible();
    expect(screen.queryByText('Changes not applied')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Apply' })).not.toHaveClass('motion-safe:animate-pending-action');
  });

  it('points to Activities when Docker rejected creation without a diagnostic', () => {
    const resource = managedService({
      dockerServiceId: null,
      health: SwarmServiceHealth.Failed,
      currentOperation: { state: SwarmServiceOperationState.Rejected } as ManagedSwarmServiceView['currentOperation'],
    });
    renderCitadel(serviceHeader(resource));
    expect(screen.getByText(/Review the last operation in Activities/)).toBeVisible();
    expect(screen.queryByText(/Check the Runtime tasks/)).not.toBeInTheDocument();
  });

  it('shows the persisted Docker rollout failure above the Service tabs', () => {
    const SubHeader = SwarmServiceFormComponents.EditForm!.SubHeader!;
    const resource = managedService({
      health: SwarmServiceHealth.Failed,
      updateMessage: 'update paused because a Task failed',
    });

    renderCitadel(<SubHeader resource={resource} />);

    expect(screen.getByText('Service operation failed')).toBeVisible();
    expect(screen.getByText('update paused because a Task failed')).toBeVisible();
  });

  it('shows a rejected operation even when the existing Service remains healthy', () => {
    const SubHeader = SwarmServiceFormComponents.EditForm!.SubHeader!;
    const resource = managedService({
      currentOperation: {
        state: SwarmServiceOperationState.Rejected,
        resultMessage: 'Docker rejected the Service update',
      } as ManagedSwarmServiceView['currentOperation'],
    });

    renderCitadel(<SubHeader resource={resource} />);

    expect(screen.getByText('Previous service operation failed')).toBeVisible();
    expect(screen.getByText(/service is currently healthy/)).toBeVisible();
    expect(screen.getByText('Docker rejected the Service update')).toBeVisible();
  });

  it.each([
    [SwarmServiceOperationState.OutcomeUnknown, 'Service operation outcome unknown'],
    [SwarmServiceOperationState.OwnershipConflict, 'Service ownership conflict'],
    [SwarmServiceOperationState.Canceled, 'Previous service operation canceled'],
    [SwarmServiceOperationState.NotAccepted, 'Previous service operation failed'],
  ])('keeps %s visible without treating healthy runtime as failed', (state, title) => {
    const SubHeader = SwarmServiceFormComponents.EditForm!.SubHeader!;
    renderCitadel(
      <SubHeader
        resource={managedService({
          currentOperation: {
            state,
            resultMessage: 'Operation requires review',
          } as ManagedSwarmServiceView['currentOperation'],
        })}
      />,
    );
    expect(screen.getByText(title)).toBeVisible();
    expect(screen.getByText(/service is currently healthy/)).toBeVisible();
    expect(screen.getByText('Operation requires review')).toBeVisible();
    expect(screen.queryByText('Service operation failed')).not.toBeInTheDocument();
  });

  it('clears the previous failure once a successful operation arrives', () => {
    const SubHeader = SwarmServiceFormComponents.EditForm!.SubHeader!;
    const resource = managedService({
      currentOperation: {
        state: SwarmServiceOperationState.Rejected,
        resultMessage: 'Update rejected',
      } as ManagedSwarmServiceView['currentOperation'],
    });
    const { rerender, container } = renderCitadel(<SubHeader resource={resource} />);
    expect(screen.getByText('Update rejected')).toBeVisible();
    rerender(
      <SubHeader
        resource={{
          ...resource,
          currentOperation: {
            ...resource.currentOperation!,
            state: SwarmServiceOperationState.Completed,
            resultMessage: null,
          },
        }}
      />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it('does not show a failure alert for a healthy Service', () => {
    const SubHeader = SwarmServiceFormComponents.EditForm!.SubHeader!;

    const { container } = renderCitadel(<SubHeader resource={managedService()} />);

    expect(container).toBeEmptyDOMElement();
  });

  it('checks an adopted tag without prompting Apply and disables checks when verification is lost', () => {
    const resource = managedService({ isAdopted: true, hasPendingDesiredChanges: false });
    const { rerender } = renderCitadel(serviceHeader(resource));
    const check = () => screen.getByRole('button', { name: 'Check for Updates' });
    expect(screen.getByRole('button', { name: 'Apply' })).not.toHaveClass('motion-safe:animate-pending-action');
    expect(check()).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Scale' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Restart Tasks' })).toBeDisabled();
    rerender(serviceHeader({ ...resource, appliedImageDigest: null }));
    expect(check()).toBeDisabled();
    rerender(serviceHeader({ ...resource, isAdopted: false }));
    expect(screen.getByRole('button', { name: 'Scale' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Restart Tasks' })).toBeEnabled();
  });

  it('explains that an adopted stopped Service must be applied to use the configured replicas', () => {
    const SubHeader = SwarmServiceFormComponents.EditForm!.SubHeader!;
    const resource = managedService({
      health: SwarmServiceHealth.Stopped,
      runningTaskCount: 0,
      desiredTaskCount: 0,
      hasPendingDesiredChanges: true,
      spec: {
        schedulingMode: SchedulingMode.Replicated,
        replicas: 1,
        image: { $type: 'External', registryId: 'registry-1', imageTag: 'redis:latest' },
      },
    });

    renderCitadel(<SubHeader resource={resource} />);

    expect(screen.getByText('Changes not applied')).toBeVisible();
    expect(screen.getByText(/Docker is currently scaled to 0.*configured for 1.*Select Apply/)).toBeVisible();
  });

  it('renders edit actions as buttons rather than orphaned dropdown items', () => {
    const ActionButtons = SwarmServiceFormComponents.EditForm!.Header.ActionButtons;
    const resource = managedService();

    renderCitadel(<ActionButtons resource={resource} />);

    expect(screen.getByRole('button', { name: 'Scale' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Apply' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Restart Tasks' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Delete' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Check for Updates' })).toBeVisible();
  });

  it('returns to the Swarm Services page after deleting from the edit page', async () => {
    const ActionButtons = SwarmServiceFormComponents.EditForm!.Header.ActionButtons;
    const resource = managedService();
    let submitted: unknown;
    server.use(
      http.delete('http://localhost/api/v1/swarmServices', async ({ request }) => {
        submitted = await request.json();
        return new HttpResponse(null, { status: 204 });
      }),
    );

    const { user } = renderCitadel(
      <Routes>
        <Route path="/swarm-services/edit/:id" element={<ActionButtons resource={resource} />} />
        <Route path="/swarm-services" element={<span>Swarm Services list</span>} />
      </Routes>,
      { route: `/swarm-services/edit/${resource.id}` },
    );

    await user.click(screen.getByRole('button', { name: 'Delete' }));
    const dialog = await screen.findByRole('dialog');
    await user.type(within(dialog).getByRole('textbox', { name: `Enter ${resource.name} to confirm` }), resource.name);
    await user.click(within(dialog).getByRole('button', { name: 'Delete' }));

    expect(await screen.findByText('Swarm Services list')).toBeVisible();
    expect(submitted).toEqual([resource.id]);
  });

  it('opens a platform-scoped duplicate draft from the resource header', async () => {
    const SecondaryActions = SwarmServiceFormComponents.EditForm!.Header.SecondaryActions!;
    const resource = managedService();
    server.use(
      http.get('http://localhost/api/v1/tags', () =>
        HttpResponse.json({
          tags: [],
          capabilities: { canRead: true, canWrite: true, canExecute: false },
        }),
      ),
    );
    const { user } = renderCitadel(
      <Routes>
        <Route path="/swarm-services/edit/:id" element={<SecondaryActions resource={resource} />} />
        <Route path="/platforms/:platformId/services/add" element={<span>Duplicate Service form</span>} />
      </Routes>,
      {
        route: `/swarm-services/edit/${resource.id}`,
        groups: {
          connectionFactory: () => new FakeRealtimeConnection().asRealtimeConnection(),
          startConnection: (connection) => connection.start(),
        },
      },
    );

    await user.click(screen.getByRole('button', { name: 'Duplicate' }));
    await user.click(screen.getByRole('menuitem', { name: /^Configuration only/ }));

    expect(await screen.findByText('Duplicate Service form')).toBeVisible();
  });

  it('opens a terminal for Tasks on the connected manager and worker nodes', async () => {
    const Runtime = SwarmServiceFormComponents.EditForm!.Tabs.find((tab) => tab.label === 'Runtime')!.Content;
    const resource = managedService();
    server.use(
      http.get(`http://localhost/api/v1/platforms/${resource.platformId}`, () =>
        HttpResponse.json({
          id: resource.platformId,
          platformDescriptor: { $type: 'DockerSwarm', nodeID: 'manager-node' },
          capabilities: { canOpenTerminal: true },
        }),
      ),
      http.get(`http://localhost/api/v1/platforms/${resource.platformId}/swarm/tasks`, () =>
        HttpResponse.json({
          items: [
            task({ id: 'local-task', name: 'redis.1', nodeId: 'manager-node', nodeHostname: 'manager' }),
            task({ id: 'remote-task', name: 'redis.2', nodeId: 'worker-node', nodeHostname: 'worker' }),
          ],
          capabilities: { canOpenTerminal: true },
        }),
      ),
      http.get(`http://localhost/api/v1/swarmServices/${resource.id}/logs`, () => HttpResponse.json({ lines: [] })),
    );

    const { user } = renderRuntime(<Runtime resource={resource} />);

    await user.click(screen.getByRole('combobox', { name: 'Service view' }));
    await user.click(screen.getByRole('option', { name: 'Terminal' }));
    expect(await screen.findByText('Terminal connected to redis.1')).toBeVisible();

    await user.click(screen.getByRole('combobox', { name: 'Task' }));
    const remoteTask = await screen.findByRole('option', { name: /redis\.2.*worker/i });
    expect(remoteTask).not.toHaveAttribute('data-disabled');
    await user.click(remoteTask);
    expect(await screen.findByText('Terminal connected to redis.2')).toBeVisible();
  });

  it('shows the standard log viewer controls for Service logs', async () => {
    const Runtime = SwarmServiceFormComponents.EditForm!.Tabs.find((tab) => tab.label === 'Runtime')!.Content;
    const resource = managedService();
    server.use(
      http.get(`http://localhost/api/v1/platforms/${resource.platformId}/swarm/tasks`, () =>
        HttpResponse.json({ items: [task({ name: '' })], capabilities: {} }),
      ),
      http.get(`http://localhost/api/v1/swarmServices/${resource.id}/logs`, () =>
        HttpResponse.json({
          lines: [
            '2026-08-06T10:00:00Z com.docker.swarm.node.id=manager-node,com.docker.swarm.service.id=docker-service-1,com.docker.swarm.task.id=task-1 service output',
            '2026-08-06T10:00:01Z managed-web.1.task-1@manager | source output',
          ],
          truncated: false,
        }),
      ),
    );

    const { user } = renderRuntime(<Runtime resource={resource} />);

    expect(await screen.findByText('service output', undefined, { timeout: 5_000 })).toBeVisible();
    expect(screen.getByText('source output')).toBeVisible();
    expect(screen.getAllByText('[managed-web.1]')).toHaveLength(2);
    expect(screen.queryByText('[]')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Timestamps' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Container filter' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Wrap Lines' })).toBeVisible();
    expect(screen.queryByRole('tablist')).not.toBeInTheDocument();
    const clear = screen.getByRole('button', { name: 'Clear Console' });
    expect(clear).toBeVisible();
    await user.click(clear);
    expect(screen.getByText('No logs available...')).toBeVisible();
  });

  it('synchronizes the Runtime summary, Tasks, and Terminal after scaling', async () => {
    const Runtime = SwarmServiceFormComponents.EditForm!.Tabs.find((tab) => tab.label === 'Runtime')!.Content;
    const resource = managedService();
    server.use(
      http.get(`http://localhost/api/v1/platforms/${resource.platformId}`, () =>
        HttpResponse.json({
          id: resource.platformId,
          platformDescriptor: { $type: 'DockerSwarm', nodeID: 'manager-node' },
          capabilities: { canOpenTerminal: true },
        }),
      ),
      http.get(`http://localhost/api/v1/platforms/${resource.platformId}/swarm/tasks`, () =>
        HttpResponse.json({ items: [task()], capabilities: { canOpenTerminal: true } }),
      ),
      http.get(`http://localhost/api/v1/swarmServices/${resource.id}/logs`, () => HttpResponse.json({ lines: [] })),
    );

    const { fake, user } = renderRuntime(<Runtime resource={resource} />);

    expect(await screen.findByText('redis.1')).toBeVisible();
    await waitFor(() => expect(fake.listenerCount('SwarmInventoryUpdated')).toBe(1));

    act(() => {
      fake.emit(
        'SwarmInventoryUpdated',
        inventory(resource.platformId, 2, 2, [task(), task({ id: 'task-2', name: 'redis.2' })]),
      );
    });

    expect(await screen.findByText('2/2')).toBeVisible();
    expect(await screen.findByText('redis.2')).toBeVisible();

    await user.click(screen.getByRole('combobox', { name: 'Service view' }));
    await user.click(screen.getByRole('option', { name: 'Terminal' }));
    expect(await screen.findByText('Terminal connected to redis.1')).toBeVisible();

    act(() => {
      fake.emit(
        'SwarmInventoryUpdated',
        inventory(resource.platformId, 3, 1, [task({ id: 'task-2', name: 'redis.2' })]),
      );
    });

    expect(await screen.findByText('1/1')).toBeVisible();
    expect(await screen.findByText('Terminal connected to redis.2')).toBeVisible();
    expect(screen.queryByText('Terminal connected to redis.1')).not.toBeInTheDocument();
  });

  it('streams node-agent statistics into the Task table and Service charts', async () => {
    const Runtime = SwarmServiceFormComponents.EditForm!.Tabs.find((tab) => tab.label === 'Runtime')!.Content;
    const resource = managedService();
    const now = Math.floor(Date.now() / 1000) - 5;
    const projectionId = '019f0000-0000-7000-8000-000000000301';
    server.use(
      http.get(`http://localhost/api/v1/platforms/${resource.platformId}/swarm/tasks`, () =>
        HttpResponse.json({ items: [task()], capabilities: {} }),
      ),
      http.get(`http://localhost/api/v1/platforms/${resource.platformId}/containers`, () =>
        HttpResponse.json({
          containers: [
            {
              id: projectionId,
              platformId: resource.platformId,
              containerId: 'abcdef012345',
              name: '/managed-web.1.task-1',
              dockerImageId: 'sha256:redis',
              created: now - 60,
              state: 'Running',
              controlState: 'Idle',
              updated: 1,
              stack: null,
              isSystem: false,
              systemRole: null,
              hasCitadelOwnershipLabels: true,
              isSwarmTask: true,
              dockerNodeId: 'manager-node',
              nodeHostname: 'manager',
              projectionObservedAt: 1,
              projectionStaleSince: null,
              projectionStaleReason: null,
              lastStats: {
                containerId: projectionId,
                cpuUsage: 10,
                memoryActive: 128,
                memoryLimit: 512,
                created: now - 60,
              },
              ports: {},
              deploymentId: null,
              stackId: null,
            },
          ],
          capabilities: {},
        }),
      ),
      http.get(
        `http://localhost/api/v1/platforms/${resource.platformId}/swarm/services/${resource.dockerServiceId}/stats`,
        () =>
          HttpResponse.json({
            dockerServiceId: resource.dockerServiceId,
            observedTasks: 0,
            expectedTasks: 1,
            complete: false,
            observedContainerProjectionIds: [projectionId],
            missingDockerNodeIds: ['manager-node'],
            oldestSampleAt: '2026-08-06T10:00:00Z',
            newestSampleAt: '2026-08-06T10:00:00Z',
            stats: [
              {
                containerId: projectionId,
                cpuUsage: 10,
                memoryActive: 128,
                memoryLimit: 512,
                created: now - 60,
              },
            ],
          }),
      ),
      http.get(`http://localhost/api/v1/swarmServices/${resource.id}/logs`, () => HttpResponse.json({ lines: [] })),
    );

    const { fake, user } = renderRuntime(<Runtime resource={resource} />);

    const taskLink = await screen.findByRole('link', { name: 'redis.1' });
    const taskRow = taskLink.closest('tr');
    expect(taskRow).not.toBeNull();
    expect(await within(taskRow!).findByText(/^10(?:[.,])00\s*%$/)).toBeVisible();
    expect(await within(taskRow!).findByRole('button', { name: 'Memory breakdown: 128 B / 512 B' })).toBeVisible();

    await user.click(screen.getByRole('combobox', { name: 'Service view' }));
    await user.click(screen.getByRole('option', { name: 'Stats' }));
    expect(await screen.findByText('CPU Usage')).toBeVisible();
    expect(await screen.findByText('Partial Service statistics')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Pause charts' })).toBeVisible();
    for (const name of ['CPU Usage', 'Memory Usage', 'Network Usage', 'Disk I/O']) {
      expect(screen.getByRole('button', { name: 'Expand ' + name })).toBeVisible();
    }
    await waitFor(() => expect(fake.listenerCount('ContainersStatsUpdated')).toBe(2));

    act(() => {
      fake.emit('ContainersStatsUpdated', [
        {
          containerId: projectionId,
          cpuUsage: 25,
          memoryActive: 256,
          memoryLimit: 512,
          created: now,
        },
      ]);
    });

    await waitFor(() => expect(within(taskRow!).getByText(/^25(?:[.,])00\s*%$/)).toBeVisible());
    expect(screen.getAllByText(/^25(?:[.,])00\s*%$/).length).toBeGreaterThanOrEqual(2);
    await waitFor(() => expect(screen.queryByText('Partial Service statistics')).not.toBeInTheDocument());
    expect(screen.getAllByText('Current')[0].nextElementSibling).toHaveTextContent('25.00%');
    await user.click(screen.getByRole('button', { name: 'Expand CPU Usage' }));
    expect(screen.queryByText('Network Usage')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Collapse CPU Usage' })).toBeVisible();
  });
});

const renderRuntime = (ui: React.ReactElement) => {
  const fake = new FakeRealtimeConnection();
  return {
    fake,
    ...renderCitadel(ui, {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    }),
  };
};

const inventory = (platformId: string, running: number, desired: number, tasks: ReturnType<typeof task>[]) => ({
  platformId,
  services: {
    items: [
      {
        id: 'docker-service-1',
        runningTaskCount: running,
        desiredTaskCount: desired,
        updateState: running === desired ? 'completed' : 'updating',
      },
    ],
  },
  tasks: { items: tasks },
});

const task = (overrides: Partial<Record<'id' | 'name' | 'nodeId' | 'nodeHostname', string>> = {}) => ({
  id: 'task-1',
  versionIndex: 1,
  name: 'redis.1',
  serviceId: 'docker-service-1',
  serviceName: 'managed-web',
  slot: 1,
  nodeId: 'manager-node',
  nodeHostname: 'manager',
  desiredState: 'Running',
  state: 'Running',
  statusMessage: null,
  error: null,
  image: 'redis:latest',
  ports: [],
  statusTimestamp: '2026-08-06T10:00:00Z',
  createdAt: '2026-08-06T09:00:00Z',
  updatedAt: '2026-08-06T10:00:00Z',
  observedAt: '2026-08-06T10:00:00Z',
  isStale: false,
  capabilities: { canOpenTerminal: true },
  ...overrides,
});

const managedService = (overrides: Partial<ManagedSwarmServiceView> = {}) =>
  ({
    id: '019fd6f2-4cdd-7cba-8d5e-cd6429b538b7',
    platformId: '019fc87c-af18-71a4-923d-c89fe6fc42c9',
    name: 'managed-web',
    dockerServiceId: 'docker-service-1',
    controlState: ResourceControlState.Idle,
    health: SwarmServiceHealth.Healthy,
    appliedImageDigest: 'sha256:applied',
    runningTaskCount: 1,
    desiredTaskCount: 1,
    spec: {
      schedulingMode: SchedulingMode.Replicated,
      replicas: 1,
      image: { $type: 'External', registryId: 'registry-1', imageTag: 'nginx:latest' },
    },
    capabilities: {
      canRead: true,
      canWrite: true,
      canExecute: true,
      canApply: true,
      canViewLogs: true,
    },
    ...overrides,
  }) as unknown as ManagedSwarmServiceView;

it('shows saved image updates only outside a service ownership review', async () => {
  const SubHeader = SwarmServiceFormComponents.EditForm!.SubHeader!;
  const resource = managedService({
    autoUpdateState: {
      status: AutoUpdateStatus.UpdateAvailable,
      lastCheckedAt: '2026-08-06T09:00:00Z',
      imageDetails: [{ os: 'linux', architecture: 'amd64', availableVersion: '1.9.0', rebuilt: false }],
    },
  });
  const { user, rerender } = renderCitadel(<SubHeader resource={resource} />);
  expect(screen.getByText('Unknown → 1.9.0')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Image details' }));
  expect(screen.getByText('nginx:latest')).toBeVisible();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog', { name: 'Image details' })).toBeNull();
  expect(screen.getByText('Apply')).toBeVisible();
  rerender(<SubHeader resource={{ ...resource, bindingStatus: 'Missing' }} />);
  expect(screen.queryByText('Apply')).toBeNull();
  expect(screen.getByText('Unknown → 1.9.0')).toBeVisible();
  rerender(
    <SubHeader resource={{ ...resource, synchronizationState: SwarmServiceSynchronizationState.OwnershipConflict }} />,
  );
  expect(screen.queryByText('Unknown → 1.9.0')).toBeNull();
});

it('directs a service with changed bindings to Apply without a duplicate pending banner', () => {
  const SubHeader = SwarmServiceFormComponents.EditForm!.SubHeader!;
  const resource = managedService({ bindingStatus: 'Changed', hasPendingDesiredChanges: true });
  const { rerender } = renderCitadel(<SubHeader resource={{ ...resource, platformStatus: PlatformStatus.Offline }} />);
  expect(screen.getByText(/Wait for the platform to reconnect/)).toBeVisible();
  expect(screen.queryByText(/Apply to use the new values/)).not.toBeInTheDocument();
  rerender(<SubHeader resource={{ ...resource, platformStatus: PlatformStatus.Online }} />);
  expect(screen.getByText(/Apply to use the new values/)).toBeVisible();
  expect(screen.queryByText('Changes not applied')).not.toBeInTheDocument();
});
