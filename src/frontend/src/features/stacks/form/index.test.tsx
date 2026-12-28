import {
  ActivityEventType,
  ActivityResourceType,
  ActivityStatus,
  LatestActivityView,
  PlatformPolicyMode,
  PlatformStatus,
  ContainerStateStatus,
  ContainerRuntimeView,
  PlatformType,
  ResourceControlState,
  StackDriftMode,
  StackDriftReport,
  StackReleaseStatus,
  StackReleaseView,
  StackReleasesView,
  StackView,
  StackSource,
  StackGitChange,
  StackUpdateBehavior,
} from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { fireEvent, screen } from '@testing-library/react';
import { StackFormComponents } from '.';

const { useReadMock, useServicesGroupMock, useStackInfoGroupMock } = vi.hoisted(() => ({
  useReadMock: vi.fn(
    (): {
      data?: { data: StackDriftReport | StackReleasesView | { policy: { mode: PlatformPolicyMode } } };
      error: unknown;
    } => ({
      data: undefined,
      error: undefined,
    }),
  ),
  useServicesGroupMock: vi.fn(() => ({
    items: [] as Array<{
      id: string;
      name: string;
      labels: Record<string, string>;
      capabilities?: { canViewLogs: boolean; canInspect: boolean };
      runningTaskCount?: number;
      tasks?: Array<{ id: string }>;
    }>,
    isLoading: false,
  })),
  useStackInfoGroupMock: vi.fn(() => ({
    containersInfo: [] as Array<Pick<ContainerRuntimeView, 'id' | 'name'> & Partial<ContainerRuntimeView>>,
    isLoading: false,
    error: undefined as string | undefined,
  })),
}));

vi.mock('@/lib/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/hooks')>()),
  useRead: useReadMock,
}));
vi.mock('@/features/swarm-resources/services/hooks/useServicesGroup', () => ({
  useServicesGroup: useServicesGroupMock,
}));
vi.mock('./hooks/useStackInfoGroup', () => ({
  useStackInfoGroup: useStackInfoGroupMock,
}));
vi.mock('@/features/swarm-resources/services/table', () => ({
  ServicesTable: ({
    items,
    taskContainers,
  }: {
    items: Array<{ id: string; name: string }>;
    taskContainers?: unknown[];
  }) => (
    <>
      <ul>
        {items.map((item) => (
          <li key={item.id}>{item.name}</li>
        ))}
      </ul>
      {taskContainers && <div>Runtime stats for {taskContainers.length} containers</div>}
    </>
  ),
}));
vi.mock('@/features/swarm-resources/services/service-info/inspect', () => ({
  ServiceInspect: ({ service }: { service: { id: string } }) => <div>Inspecting {service.id}</div>,
}));
vi.mock('@/features/swarm-services/form/service-terminal', () => ({
  ServiceTerminal: ({ tasks }: { tasks: unknown[] }) => <div>Terminal tasks: {tasks.length}</div>,
}));

vi.mock('@/lib/monaco', () => ({
  MonacoDiff: () => null,
  MonacoEditor: () => null,
  MonacoToArrayEditor: () => null,
}));
vi.mock('@/features/git-repos/browser/compare-dialog', () => ({
  GitRepositoryCompareAction: ({
    repositoryId,
    baseCommitSha,
    headCommitSha,
  }: {
    repositoryId: string;
    baseCommitSha: string;
    headCommitSha: string;
  }) => (
    <button data-repository={repositoryId} data-base={baseCommitSha} data-head={headCommitSha}>
      View changes
    </button>
  ),
}));
vi.mock('@/features/docker-resources/containers/container-info/container-logs', () => ({
  StackLogs: ({ containers }: { containers: string[] }) => <div>Logs for {containers.join(', ')}</div>,
}));
vi.mock('@/features/docker-resources/containers/container-info/stack-stats', () => ({
  StackStats: ({ containers }: { containers: unknown[] }) => <div>Stats for {containers.length} containers</div>,
}));
vi.mock('monaco-editor', () => ({ MarkerSeverity: { Warning: 4 } }));

const driftPolicy = {
  mode: StackDriftMode.Disabled,
  alertOnDrift: false,
  autoResumePausedContainers: false,
  autoStartStoppedContainers: false,
  markDegraded: false,
  removeExtraContainers: false,
};

const stack = (platformType: PlatformType): StackView =>
  ({
    id: '019f0000-0000-7000-8000-000000000001',
    platformType,
    status: StackReleaseStatus.Healthy,
    hasApplied: true,
    driftPolicy,
  }) as StackView;

describe('Stack subheader', () => {
  beforeEach(() => useReadMock.mockReset());

  it('compares the deployed source commit and emphasizes Redeploy for an available Git update', () => {
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;
    const ActionButtons = StackFormComponents.EditForm!.Header.ActionButtons;
    const resource: StackView = {
      ...stack(PlatformType.Docker),
      name: 'web',
      status: StackReleaseStatus.Healthy,
      source: { sourceType: StackSource.Git, gitRepositoryId: 'repo', resolvedCommitSha: 'deployed' },
      stackUpdateState: {
        $type: 'Git',
        recreateStackOnNewImageState: {},
        recreateStackOnNewCommitState: {
          currentCommitSha: 'old-check',
          remoteCommitSha: 'available',
          lastCheckedAt: '',
        },
      },
    };
    const page = (stack: StackView) => (
      <>
        <ActionButtons resource={stack} />
        <SubHeader resource={stack} />
      </>
    );
    const { rerender } = renderCitadel(page(resource));
    const button = screen.getByRole('button', { name: 'View changes' });
    expect(button).toHaveAttribute('data-repository', 'repo');
    expect(button).toHaveAttribute('data-base', 'deployed');
    expect(button).toHaveAttribute('data-head', 'available');
    expect(screen.getByRole('button', { name: 'Redeploy' })).toHaveAttribute('data-variant', 'default');
    rerender(page({ ...resource, source: { ...resource.source!, resolvedCommitSha: 'available' } }));
    expect(screen.queryByRole('button', { name: 'View changes' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Redeploy' })).toHaveAttribute('data-variant', 'outline');
  });

  it.each([
    [StackGitChange.MissingConfiguration, /restore it in Git or update the file path/i],
    [StackGitChange.UnsupportedSource, /remove symlinks and submodules/i],
  ] as const)('explains %s and keeps the diff available without prompting Redeploy', (change, message) => {
    const Actions = StackFormComponents.EditForm!.Header.ActionButtons;
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;
    const resource: StackView = {
      ...stack(PlatformType.Docker),
      status: StackReleaseStatus.Healthy,
      stackSource: StackSource.Git,
      hasPendingDesiredChanges: true,
      source: { sourceType: StackSource.Git, gitRepositoryId: 'repo', resolvedCommitSha: 'base' },
      stackUpdateState: {
        $type: 'Git',
        recreateStackOnNewImageState: {},
        recreateStackOnNewCommitState: {
          currentCommitSha: 'base',
          remoteCommitSha: 'head',
          change,
          lastCheckedAt: '2026-07-26T12:00:00Z',
        },
      },
    };
    renderCitadel(
      <>
        <Actions resource={resource} />
        <SubHeader resource={resource} />
      </>,
    );
    expect(screen.getByText(message)).toBeVisible();
    expect(screen.getByRole('button', { name: 'View changes' })).toHaveAttribute('data-head', 'head');
    expect(screen.getByRole('button', { name: 'Redeploy' })).not.toHaveClass('motion-safe:animate-pending-action');
    expect(screen.queryByText(/to apply the update to this/i)).not.toBeInTheDocument();
  });

  it.each([PlatformType.Docker, PlatformType.DockerSwarm])(
    'pulses Redeploy only for a pending Git configuration change on %s',
    async (type) => {
      const Actions = StackFormComponents.EditForm!.Header.ActionButtons;
      const resource = (configurationChanged: boolean, deployed = 'base'): StackView => ({
        ...stack(type),
        name: 'web',
        stackSource: StackSource.Git,
        status: StackReleaseStatus.Healthy,
        source: { sourceType: StackSource.Git, resolvedCommitSha: deployed },
        stackUpdateState: {
          $type: 'Git',
          recreateStackOnNewImageState: {},
          recreateStackOnNewCommitState: {
            currentCommitSha: 'base',
            remoteCommitSha: 'head',
            change: configurationChanged ? StackGitChange.Configuration : StackGitChange.Watched,
            lastCheckedAt: '',
          },
        },
      });
      const { user, rerender } = renderCitadel(<Actions resource={resource(false)} />);
      const button = () => screen.getByRole('button', { name: 'Redeploy' });
      const pulse = 'motion-safe:animate-pending-action';
      expect(button()).toHaveAttribute('data-variant', 'default');
      expect(button()).not.toHaveClass(pulse);
      rerender(<Actions resource={resource(true)} />);
      expect(button()).toHaveClass(pulse);
      await user.hover(button());
      expect(await screen.findByRole('tooltip')).toHaveTextContent('configuration changes from Git');
      await user.unhover(button());
      const pinned = {
        ...resource(true),
        spec: {
          $type: 'Git',
          gitRepoId: 'repo',
          branch: 'main',
          commitSha: 'base',
          updateBehavior: StackUpdateBehavior.Disabled,
        },
      } as StackView;
      rerender(<Actions resource={pinned} />);
      expect(button()).not.toHaveClass(pulse);
      expect(button()).toHaveAttribute('data-variant', 'outline');
      rerender(<Actions resource={{ ...pinned, hasPendingDesiredChanges: true }} />);
      expect(button()).toHaveClass(pulse);
      rerender(<Actions resource={{ ...resource(true), platformStatus: PlatformStatus.Offline }} />);
      expect(button()).not.toHaveClass(pulse);
      rerender(<Actions resource={resource(true, 'different-base')} />);
      expect(button()).not.toHaveClass(pulse);
      rerender(<Actions resource={resource(true, 'head')} />);
      expect(button()).not.toHaveClass(pulse);
      expect(button()).toHaveAttribute('data-variant', 'outline');
    },
  );

  it.each([PlatformType.Docker, PlatformType.DockerSwarm])('highlights the first Deploy on %s', (type) => {
    const Actions = StackFormComponents.EditForm!.Header.ActionButtons;
    renderCitadel(
      <Actions
        resource={{
          ...stack(type),
          status: StackReleaseStatus.Created,
          hasApplied: false,
          name: 'web',
          hasPendingDesiredChanges: false,
        }}
      />,
    );
    expect(screen.getByRole('button', { name: 'Deploy' })).toHaveClass('motion-safe:animate-pending-action');
  });

  it.each([StackReleaseStatus.Healthy, StackReleaseStatus.Failed, StackReleaseStatus.Stopped])(
    'keeps the first Deploy action for a %s import until a full Apply succeeds',
    (status) => {
      const Actions = StackFormComponents.EditForm!.Header.ActionButtons;
      const resource = { ...stack(PlatformType.Docker), status, hasApplied: false };
      const { rerender } = renderCitadel(<Actions resource={resource} />);
      expect(screen.getByRole('button', { name: 'Deploy' })).toBeVisible();
      rerender(<Actions resource={{ ...resource, hasApplied: true }} />);
      expect(screen.getByRole('button', { name: 'Redeploy' })).toBeVisible();
    },
  );

  it('highlights pending configuration independently of image and Git updates', async () => {
    const Actions = StackFormComponents.EditForm!.Header.ActionButtons;
    const resource = { ...stack(PlatformType.Docker), name: 'web', status: StackReleaseStatus.Healthy };
    const { user, rerender } = renderCitadel(<Actions resource={resource} />);
    const button = () => screen.getByRole('button', { name: 'Redeploy' });
    expect(button()).toHaveAttribute('data-variant', 'outline');
    rerender(<Actions resource={{ ...resource, hasPendingDesiredChanges: true }} />);
    expect(button()).toHaveAttribute('data-variant', 'default');
    await user.click(button());
    expect(screen.getByRole('dialog')).toBeInTheDocument();
  });

  it('emphasizes Redeploy when a service image has an update', () => {
    const ActionButtons = StackFormComponents.EditForm!.Header.ActionButtons;
    const resource = { ...stack(PlatformType.DockerSwarm), name: 'web', status: StackReleaseStatus.Healthy };
    const { rerender } = renderCitadel(<ActionButtons resource={resource} />);
    expect(screen.getByRole('button', { name: 'Redeploy' })).toHaveAttribute('data-variant', 'outline');
    rerender(
      <ActionButtons
        resource={{
          ...resource,
          stackUpdateState: {
            $type: 'WebEditor',
            recreateStackOnNewImageState: {
              autoUpdateStates: [
                {
                  imageName: 'nginx:latest',
                  serviceName: 'web',
                  currentDigest: 'sha256:current',
                  remoteDigest: 'sha256:new',
                  lastCheckedAt: '2026-09-29T12:00:00Z',
                  updateAvailable: true,
                },
              ],
            },
          },
        }}
      />,
    );
    expect(screen.getByRole('button', { name: 'Redeploy' })).toHaveAttribute('data-variant', 'default');
    expect(screen.getByRole('button', { name: 'Redeploy' })).not.toHaveClass('motion-safe:animate-pending-action');
  });

  const failedApply: LatestActivityView = {
    id: 'failed-apply',
    resourceType: ActivityResourceType.Stack,
    eventType: ActivityEventType.StackApplied,
    status: ActivityStatus.Failure,
    createdAt: '2026-09-29T12:00:00Z',
    info: { $type: 'StackApplied', stack: null, result: { message: 'Docker rejected the stack update' } },
  };

  it.each(['StackApplied', 'StackRollback'] as const)(
    'distinguishes a previous failed %s from healthy runtime',
    (type) => {
      const SubHeader = StackFormComponents.EditForm!.SubHeader!;
      const latestActivityView: LatestActivityView = {
        ...failedApply,
        info:
          type === 'StackApplied'
            ? failedApply.info
            : {
                $type: 'StackRollback',
                oldStack: null,
                newStack: null,
                result: { message: 'Rollback failed' },
              },
      };
      renderCitadel(
        <SubHeader
          resource={{ ...stack(PlatformType.DockerSwarm), status: StackReleaseStatus.Healthy, latestActivityView }}
        />,
      );
      expect(screen.getByText('Previous stack operation failed')).toBeVisible();
      expect(screen.getByText(/stack is currently healthy/)).toBeVisible();
      expect(screen.queryByText('Last operation failed')).not.toBeInTheDocument();
    },
  );

  it('retains failure details until a successful operation replaces them', () => {
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;
    const resource = {
      ...stack(PlatformType.DockerSwarm),
      status: StackReleaseStatus.Degraded,
      latestActivityView: failedApply,
    };
    const { rerender } = renderCitadel(<SubHeader resource={resource} />);
    expect(screen.getByText('Last operation failed')).toBeVisible();
    expect(screen.getByText('Docker rejected the stack update')).toBeVisible();
    rerender(
      <SubHeader
        resource={{
          ...resource,
          status: StackReleaseStatus.Healthy,
          latestActivityView: { ...failedApply, status: ActivityStatus.Success },
        }}
      />,
    );
    expect(screen.queryByText('Last operation failed')).not.toBeInTheDocument();
    expect(screen.queryByText('Previous stack operation failed')).not.toBeInTheDocument();
    expect(screen.queryByText('Docker rejected the stack update')).not.toBeInTheDocument();
  });

  it('summarizes the runtime check separately from the last operation and expands its findings', () => {
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;
    const findings = ['counter — Set a memory limit.', 'redis — Enable no-new-privileges.'];
    renderCitadel(
      <SubHeader
        resource={{
          ...stack(PlatformType.Docker),
          status: StackReleaseStatus.Healthy,
          latestActivityView: {
            ...failedApply,
            eventType: ActivityEventType.StackRuntimeFindingsChanged,
            status: ActivityStatus.Warning,
            info: { $type: 'StackRuntimeFindingsChanged', revision: 8, findings, truncated: false },
          },
        }}
      />,
    );
    expect(screen.queryByText('Last operation warning')).not.toBeInTheDocument();
    expect(screen.getByText('Runtime security check')).toBeVisible();
    const summary = screen.getByText(/2 policy findings/);
    expect(summary.closest('details')).not.toHaveAttribute('open');
    fireEvent.click(summary);
    for (const message of findings) {
      const [service, reason] = message.split(' — ');
      expect(screen.getByText(service)).toBeVisible();
      expect(screen.getByText(reason)).toBeVisible();
    }
    fireEvent.click(summary);
    expect(screen.getByText('Set a memory limit.')).not.toBeVisible();
  });

  it('keeps policy findings in the last-operation warning', () => {
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;
    renderCitadel(
      <SubHeader
        resource={{
          ...stack(PlatformType.DockerSwarm),
          status: StackReleaseStatus.Healthy,
          latestActivityView: {
            ...failedApply,
            status: ActivityStatus.Warning,
            info: {
              $type: 'StackApplied',
              stack: null,
              result: {
                message: 'Stack deployment completed.',
                warnings: ['Service web: Set a memory ceiling.', 'Service web: Remove host devices.'],
                notices: ['Citadel will leave no-new-privileges unchanged.'],
              },
            },
          },
        }}
      />,
    );
    expect(screen.getByText('Last operation warning')).toBeVisible();
    const summary = screen.getByText('2 policy findings');
    expect(summary.closest('details')).not.toHaveAttribute('open');
    fireEvent.click(summary);
    expect(screen.getByText('web')).toBeVisible();
    expect(screen.getByText('Set a memory ceiling.')).toBeVisible();
    expect(screen.getByText('Remove host devices.')).toBeVisible();
    expect(screen.queryByText('Stack deployment completed.')).not.toBeInTheDocument();
    expect(screen.queryByText('Citadel will leave no-new-privileges unchanged.')).not.toBeInTheDocument();
    fireEvent.click(summary);
    expect(screen.getByText('Set a memory ceiling.')).not.toBeVisible();
  });

  it.each(['StackApplied', 'StackRollback', 'StackPolicyEvaluated', 'StackRuntimeFindingsChanged'] as const)(
    'hides the saved %s findings when protections are disabled',
    (type) => {
      const SubHeader = StackFormComponents.EditForm!.SubHeader!;
      const findings = ['Service db: set a private cgroup namespace.'];
      const info: LatestActivityView['info'] =
        type === 'StackRuntimeFindingsChanged'
          ? { $type: type, findings, revision: 1, truncated: false }
          : type === 'StackPolicyEvaluated'
            ? { $type: type, findings, revision: 1, operation_id: 'start', action: 'Start' }
            : { $type: type, result: { message: 'Stack deployment completed.', warnings: findings } };
      const resource = {
        ...stack(PlatformType.Docker),
        platformId: 'p',
        status: StackReleaseStatus.Healthy,
        latestActivityView: { ...failedApply, status: ActivityStatus.Warning, info },
      };
      useReadMock.mockReturnValue({
        data: { data: { policy: { mode: PlatformPolicyMode.Evaluate } } },
        error: undefined,
      });
      const { rerender } = renderCitadel(<SubHeader resource={resource} />);
      expect(screen.getByText(/Last operation warning|Runtime security check/)).toBeVisible();
      useReadMock.mockReturnValue({
        data: { data: { policy: { mode: PlatformPolicyMode.Disabled } } },
        error: undefined,
      });
      rerender(<SubHeader resource={resource} />);
      expect(screen.queryByText(/Last operation warning|Runtime security check/)).not.toBeInTheDocument();
      expect(screen.queryByText('set a private cgroup namespace.')).not.toBeInTheDocument();
    },
  );

  it('keeps the Stack failure visible without replaying disabled policy findings', () => {
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;
    const warnings = ['Service db: set a private cgroup namespace.'];
    const activity: LatestActivityView = {
      ...failedApply,
      info: { $type: 'StackApplied', result: { message: 'Port already allocated.', warnings } },
    };
    useReadMock.mockReturnValue({
      data: { data: { policy: { mode: PlatformPolicyMode.Disabled } } },
      error: undefined,
    });
    renderCitadel(
      <SubHeader
        resource={{
          ...stack(PlatformType.Docker),
          platformId: 'p',
          status: StackReleaseStatus.Failed,
          latestActivityView: activity,
        }}
      />,
    );
    expect(screen.getByText('Port already allocated.')).toBeVisible();
    expect(screen.queryByText(/Service db:/)).not.toBeInTheDocument();
    expect(activity.info).toMatchObject({ result: { warnings: ['Service db: set a private cgroup namespace.'] } });
  });

  it.each(['StackDegraded', 'StackDriftDetected'] as const)('clears a %s warning when runtime recovers', (type) => {
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;
    const resource = {
      ...stack(PlatformType.DockerSwarm),
      status: StackReleaseStatus.Degraded,
      latestActivityView: {
        ...failedApply,
        status: ActivityStatus.Warning,
        info: { $type: type, reason: 'Service unavailable', fingerprint: 'drift' },
      },
    };
    const { rerender } = renderCitadel(<SubHeader resource={resource} />);
    expect(screen.getByText('Service unavailable')).toBeVisible();
    rerender(<SubHeader resource={{ ...resource, status: StackReleaseStatus.Healthy }} />);
    expect(screen.queryByText('Service unavailable')).not.toBeInTheDocument();
  });

  it('does not show Standalone drift guidance for a Swarm Stack', () => {
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;

    renderCitadel(<SubHeader resource={stack(PlatformType.DockerSwarm)} />);

    expect(screen.queryByText('Drift detection disabled')).not.toBeInTheDocument();
    expect(useReadMock).toHaveBeenCalledWith(
      'getStackDrift',
      { stackId: '019f0000-0000-7000-8000-000000000001' },
      { enabled: false },
    );
  });

  it('explains an unhealthy service once and points to diagnostics', () => {
    useReadMock.mockReturnValue({
      data: {
        data: {
          stackId: 'stack',
          platformId: 'platform',
          hasDrift: true,
          hasAutoFixableDrift: false,
          hasStructuralDrift: false,
          drifts: [
            {
              $type: 'ContainerUnhealthy',
              containerId: 'container',
              serviceName: 'counter',
              healthStatus: 'unhealthy',
            },
          ],
        },
      },
      error: undefined,
    });
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;
    renderCitadel(
      <SubHeader
        resource={{
          ...stack(PlatformType.Docker),
          status: StackReleaseStatus.Degraded,
          driftPolicy: { ...driftPolicy, mode: StackDriftMode.DetectOnly },
        }}
      />,
    );
    expect(screen.getByText('counter failed its Docker health check')).toBeVisible();
    expect(screen.getByText(/Open Services to review container health and logs/)).toBeVisible();
  });

  it('shows the server validation message when a drift check fails', () => {
    useReadMock.mockReturnValue({
      data: undefined,
      error: {
        status: 400,
        error: {
          status: 400,
          errors: { $: ['Git Stack drift requires materialized source.'] },
        },
      },
    });
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;
    renderCitadel(
      <SubHeader
        resource={{
          ...stack(PlatformType.Docker),
          status: StackReleaseStatus.Healthy,
          driftPolicy: { ...driftPolicy, mode: StackDriftMode.DetectOnly },
        }}
      />,
    );
    expect(screen.getByText('Git Stack drift requires materialized source.')).toBeInTheDocument();
    expect(screen.queryByText('Unable to check stack drift.')).not.toBeInTheDocument();
    useReadMock.mockReturnValue({ data: undefined, error: undefined });
  });

  it('disables drift reads while a stack operation is processing', () => {
    useReadMock.mockClear();
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;
    const resource = {
      ...stack(PlatformType.Docker),
      status: StackReleaseStatus.Healthy,
      controlState: ResourceControlState.Processing,
      driftPolicy: { ...driftPolicy, mode: StackDriftMode.DetectOnly },
    } as StackView;
    renderCitadel(<SubHeader resource={resource} />);
    expect(useReadMock).toHaveBeenCalledWith('getStackDrift', { stackId: resource.id }, { enabled: false });
  });

  it('keeps the drift guidance for a Standalone Stack', () => {
    const SubHeader = StackFormComponents.EditForm!.SubHeader!;

    renderCitadel(<SubHeader resource={stack(PlatformType.Docker)} />);

    expect(screen.getByText('Drift detection disabled')).toBeInTheDocument();
  });
});

describe('Stack tabs', () => {
  const servicesTab = StackFormComponents.EditForm!.Tabs!.find((tab) => tab.label === 'Services')!;
  const Releases = StackFormComponents.EditForm!.Tabs!.find((tab) => tab.label === 'Releases')!.Content;

  it('distinguishes a release query failure from an empty history', () => {
    useReadMock.mockReturnValue({ error: { status: 403 } });
    renderCitadel(<Releases resource={stack(PlatformType.Docker)} />);
    expect(screen.getByText('Could not load Stack releases')).toBeVisible();
    expect(screen.queryByText(/No releases yet/)).toBeNull();
  });

  it.each([StackSource.Host, StackSource.Git, StackSource.WebEditor])(
    'marks the deployed %s release as current and only offers rollback on older versions',
    (source) => {
      const release = {
        id: 'current',
        version: '2',
        createdAt: '2026-01-01T00:00:00Z',
        status: StackReleaseStatus.Healthy,
        spec: { $type: source, gitRepoId: 'repo', branch: 'main' },
        source:
          source === StackSource.Git
            ? { sourceType: source, gitRepositoryId: 'repo', resolvedCommitSha: 'a'.repeat(40) }
            : null,
      } as StackReleaseView;
      const releases = [release, { ...release, id: 'older', version: '1' }];
      useReadMock.mockReturnValue({ data: { data: { releases } }, error: undefined });
      renderCitadel(<Releases resource={{ ...stack(PlatformType.Docker), currentStackReleaseId: 'current' }} />);
      expect(screen.getByText('Current')).toBeVisible();
      expect(screen.getAllByTitle('Preview Config')[0]).toBeEnabled();
      const buttons = screen.getAllByRole('button', { name: 'Rollback' });
      expect(buttons[0]).toBeDisabled();
      expect(buttons[1]).toBeEnabled();
    },
  );

  it.each([
    ['repo', 'a'.repeat(40), true],
    ['repo', 'b'.repeat(64), true],
    ['repo', 'abc1234', false],
    ['other', 'a'.repeat(40), false],
    ['repo', '', false],
  ] as const)(
    'checks the recorded Git revision before rollback (%s, %s)',
    (gitRepositoryId, resolvedCommitSha, allowed) => {
      const release = {
        id: 'release',
        version: '1',
        createdAt: '2026-01-01T00:00:00Z',
        status: StackReleaseStatus.Healthy,
        spec: { $type: 'Git', gitRepoId: 'repo', branch: 'main', updateBehavior: StackUpdateBehavior.Disabled },
        source: resolvedCommitSha ? { sourceType: StackSource.Git, gitRepositoryId, resolvedCommitSha } : null,
      } as StackReleaseView;
      useReadMock.mockReturnValue({ data: { data: { releases: [release] } }, error: undefined });
      renderCitadel(<Releases resource={stack(PlatformType.Docker)} />);
      expect(screen.getByRole('button', { name: 'Rollback' }).hasAttribute('disabled')).toBe(!allowed);
    },
  );

  beforeEach(() => {
    useServicesGroupMock.mockReturnValue({ items: [], isLoading: false });
    useStackInfoGroupMock.mockReturnValue({
      containersInfo: [] as Array<Pick<ContainerRuntimeView, 'id' | 'name'> & Partial<ContainerRuntimeView>>,
      isLoading: false,
      error: undefined,
    });
  });

  it('enables Services for an applied Swarm Stack', () => {
    const resource = {
      ...stack(PlatformType.DockerSwarm),
      status: StackReleaseStatus.Healthy,
    } as StackView;

    expect(servicesTab.disabled?.(resource)).toBe(false);
  });

  it('keeps Services disabled for an unapplied draft', () => {
    expect(
      servicesTab.disabled?.({
        ...stack(PlatformType.DockerSwarm),
        status: StackReleaseStatus.Created,
        hasApplied: false,
      }),
    ).toBe(true);
  });

  it('shows only Services owned by the current Stack', () => {
    const resource = {
      ...stack(PlatformType.DockerSwarm),
      platformId: '019f0000-0000-7000-8000-000000000010',
      status: StackReleaseStatus.Healthy,
    } as StackView;
    useServicesGroupMock.mockReturnValue({
      isLoading: false,
      items: [
        { id: 'owned', name: 'redis-test_web', labels: { 'com.citadel.stack-id': resource.id } },
        {
          id: 'other',
          name: 'another-stack_api',
          labels: { 'com.citadel.stack-id': '019f0000-0000-7000-8000-000000000099' },
        },
      ],
    });
    const Content = servicesTab.Content;

    renderCitadel(<Content resource={resource} />);

    expect(screen.getAllByText('redis-test_web')).not.toHaveLength(0);
    expect(screen.queryByText('another-stack_api')).not.toBeInTheDocument();
  });

  it('uses the standard Stack runtime controls for Swarm Services', async () => {
    const resource = {
      ...stack(PlatformType.DockerSwarm),
      platformId: '019f0000-0000-7000-8000-000000000010',
      status: StackReleaseStatus.Healthy,
    } as StackView;
    useServicesGroupMock.mockReturnValue({
      isLoading: false,
      items: [
        {
          id: 'web',
          name: 'redis-test_web',
          labels: { 'com.citadel.stack-id': resource.id },
          capabilities: { canViewLogs: true, canInspect: true },
          runningTaskCount: 1,
          tasks: [{ id: 'web-task' }],
        },
        {
          id: 'worker',
          name: 'redis-test_worker',
          labels: { 'com.citadel.stack-id': resource.id },
          capabilities: { canViewLogs: true, canInspect: true },
          runningTaskCount: 1,
          tasks: [{ id: 'worker-task' }],
        },
      ],
    });
    useStackInfoGroupMock.mockReturnValue({
      isLoading: false,
      error: undefined,
      containersInfo: [
        {
          id: 'container-web',
          name: '/redis-test_web.1.task-id',
          isSwarmTask: true,
        },
        {
          id: 'container-worker',
          name: '/redis-test_worker.1.task-id',
          isSwarmTask: true,
        },
      ],
    });
    const Content = servicesTab.Content;

    const { user } = renderCitadel(<Content resource={resource} />);
    const viewSelector = () => screen.getByRole('combobox', { name: 'Stack view' });
    const selectView = async (name: string) => {
      await user.click(viewSelector());
      await user.click(screen.getByRole('option', { name }));
    };

    expect(viewSelector()).toHaveTextContent('Logs');
    expect(screen.queryByRole('tablist')).not.toBeInTheDocument();
    expect(screen.getByText('Runtime stats for 2 containers')).toBeVisible();
    expect(screen.getByText('Logs for redis-test_web.1.task-id, redis-test_worker.1.task-id')).toBeVisible();
    expect(screen.queryByRole('combobox', { name: 'Service' })).not.toBeInTheDocument();

    await selectView('Terminal');
    expect(screen.getByText('Terminal tasks: 2')).toBeVisible();
    expect(screen.queryByRole('combobox', { name: 'Service' })).not.toBeInTheDocument();

    await selectView('Inspect');
    expect(screen.getByText('Inspecting web')).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Service filter' }));
    await user.click(screen.getByRole('button', { name: 'redis-test_worker' }));
    expect(screen.getByText('Inspecting worker')).toBeVisible();

    await selectView('Stats');
    expect(screen.getByText('Stats for 2 containers')).toBeVisible();
  });

  it('shows linked Compose containers until the first Swarm Apply creates Services', async () => {
    const resource = {
      ...stack(PlatformType.DockerSwarm),
      platformId: '019f0000-0000-7000-8000-000000000010',
      status: StackReleaseStatus.Healthy,
      capabilities: { canViewLogs: false, canInspect: false, canOpenTerminal: false },
    } as StackView;
    useStackInfoGroupMock.mockReturnValue({
      isLoading: false,
      error: undefined,
      containersInfo: [
        {
          id: '9964fd452f13',
          name: '/demo-app',
          image: 'example/demo-app:latest',
          imageId: 'sha256:demo-app',
          state: ContainerStateStatus.Running,
          controlState: ResourceControlState.Idle,
          isSystem: false,
          systemRole: null,
          hasCitadelOwnershipLabels: true,
          isSwarmTask: false,
          stackId: resource.id,
        },
      ],
    });
    const Content = servicesTab.Content;

    const { user } = renderCitadel(<Content resource={resource} />);

    expect(screen.getByText('Awaiting first Swarm Apply')).toBeInTheDocument();
    expect(screen.getByText('demo-app')).toBeInTheDocument();
    expect(screen.getByRole('columnheader', { name: 'Health' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Health: Unknown' })).toBeVisible();
    const viewSelector = screen.getByRole('combobox', { name: 'Stack view' });
    expect(viewSelector).toHaveTextContent('Stats');
    await user.click(viewSelector);
    for (const name of ['Logs', 'Inspect', 'Terminal']) {
      expect(screen.getByRole('option', { name })).toHaveAttribute('aria-disabled', 'true');
    }
  });

  it('shows a failed Compose lookup instead of an empty Swarm inventory', () => {
    const resource = { ...stack(PlatformType.DockerSwarm), platformId: 'p1' } as StackView;
    useStackInfoGroupMock.mockReturnValue({
      isLoading: false,
      error: 'Could not load Stack containers.',
      containersInfo: [],
    });
    const Content = servicesTab.Content;
    renderCitadel(<Content resource={resource} />);
    expect(screen.getByText('Could not load Stack containers.')).toBeVisible();
    expect(screen.queryByText('No Stack services found.')).not.toBeInTheDocument();
  });

  it('does not present Swarm task containers as a pending Compose project', () => {
    const resource = {
      ...stack(PlatformType.DockerSwarm),
      platformId: '019f0000-0000-7000-8000-000000000010',
      status: StackReleaseStatus.Healthy,
    } as StackView;
    useStackInfoGroupMock.mockReturnValue({
      isLoading: false,
      error: undefined,
      containersInfo: [
        {
          id: 'task-container',
          name: '/redis-test_web.1.task',
          image: 'redis:latest',
          imageId: 'sha256:redis',
          state: ContainerStateStatus.Running,
          controlState: ResourceControlState.Idle,
          isSystem: false,
          systemRole: null,
          hasCitadelOwnershipLabels: true,
          isSwarmTask: true,
          stackId: resource.id,
        },
      ],
    });
    const Content = servicesTab.Content;

    renderCitadel(<Content resource={resource} />);

    expect(screen.queryByText('Awaiting first Swarm Apply')).not.toBeInTheDocument();
  });
});

it('shows the binding notice for a deployed Stack until the full Apply completes', () => {
  const SubHeader = StackFormComponents.EditForm!.SubHeader!;
  const resource = {
    ...stack(PlatformType.Docker),
    status: StackReleaseStatus.Healthy,
    hasPendingDesiredChanges: true,
    bindingStatus: 'Changed',
  };
  const { rerender } = renderCitadel(<SubHeader resource={resource} />);
  expect(screen.getByText('Redeployment required')).toBeVisible();
  rerender(<SubHeader resource={{ ...resource, bindingStatus: undefined, hasPendingDesiredChanges: false }} />);
  expect(screen.queryByText('Redeployment required')).not.toBeInTheDocument();
});
