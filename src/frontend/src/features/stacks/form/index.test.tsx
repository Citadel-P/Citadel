import { http, HttpResponse } from 'msw';
import { server } from '@/test/server';
import * as viewport from '@/hooks/use-mobile';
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
import { ResourceDetailHeader } from '@/components/custom/resource-detail-header';
import { renderCitadel } from '@/test/render-citadel';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import { StackFormComponents } from '.';
import { StackGroupActions } from '../actions';

const { useReadMock, useServicesGroupMock, useStackInfoGroupMock } = vi.hoisted(() => ({
  useReadMock: vi.fn(
    (): {
      data?: {
        data:
          | StackDriftReport
          | StackReleasesView
          | { policy: { mode: PlatformPolicyMode } }
          | { id: string; authentication: { isSharedAccount: boolean }; authorization: { isAdministrator: boolean } };
      };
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
  MonacoDiff: ({ title, original, modified }: { title: string; original: string; modified: string }) => (
    <div aria-label={title}>
      <pre data-testid="saved">{original}</pre>
      <pre data-testid="release">{modified}</pre>
    </div>
  ),
  MonacoEditor: ({ title, value }: { title: string; value: string }) => <pre aria-label={title}>{value}</pre>,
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

  it.each([StackSource.Host, StackSource.Git, StackSource.WebEditor])(
    'shows one deployment action in both header layouts for %s',
    async (stackSource) => {
      const { ActionButtons, PrimaryAction } = StackFormComponents.EditForm!.Header;
      const header = (hasApplied: boolean) => {
        const resource = { ...stack(PlatformType.Docker), stackSource, platformId: 'platform', hasApplied };
        return (
          <ResourceDetailHeader
            icon={null}
            description="Test stack"
            primaryAction={PrimaryAction && <PrimaryAction resource={resource} />}
            actions={<ActionButtons resource={resource} />}>
            Web
          </ResourceDetailHeader>
        );
      };
      const { user, rerender } = renderCitadel(header(false));
      const button = (name: string) => screen.getByRole('button', { name });
      expect(button('Deploy')).toBeEnabled();
      expect(button('Deploy').closest('[data-slot="button-group"]')).toBeNull();
      await user.click(button('Collapse resource header'));
      expect(button('Deploy')).toBeEnabled();
      await user.click(button('More actions'));
      expect(button('Deploy')).toBeEnabled();
      rerender(header(true));
      expect(button('Redeploy')).toBeEnabled();
      await user.click(button('Expand resource header'));
      expect(button('Redeploy')).toBeEnabled();
      expect(button('Redeploy').closest('[data-slot="button-group"]')).toBeNull();
      expect(button('Stop').closest('[data-slot="button-group"]')).toContainElement(button('Pause'));
    },
  );

  it.each([StackSource.Host, StackSource.Git, StackSource.WebEditor])(
    'separates Write, Execute and Apply for %s actions',
    (stackSource) => {
      const { ActionButtons } = StackFormComponents.EditForm!.Header;
      const actions = (status: StackReleaseStatus, canExecute: boolean, canApply = false) => (
        <ActionButtons
          resource={{
            ...stack(PlatformType.Docker),
            stackSource,
            status,
            platformId: 'platform',
            capabilities: { canRead: true, canWrite: true, canExecute, canApply } as StackView['capabilities'],
          }}
        />
      );
      const { rerender } = renderCitadel(actions(StackReleaseStatus.Healthy, false));
      const button = (name: string) => screen.getByRole('button', { name });
      expect(button('Redeploy')).toBeDisabled();
      expect(button('Stop')).toBeDisabled();
      expect(button('Pause')).toBeDisabled();
      rerender(actions(StackReleaseStatus.Stopped, false));
      expect(button('Start')).toBeDisabled();
      rerender(actions(StackReleaseStatus.Paused, false));
      expect(button('Resume')).toBeDisabled();
      rerender(actions(StackReleaseStatus.Healthy, true));
      expect(button('Stop')).toBeEnabled();
      expect(button('Pause')).toBeEnabled();
      expect(button('Redeploy')).toBeDisabled();
      rerender(actions(StackReleaseStatus.Healthy, true, true));
      expect(button('Redeploy')).toBeEnabled();
    },
  );

  it('starts and stops an imported Host Stack with Execute before its first deployment', async () => {
    const { ActionButtons } = StackFormComponents.EditForm!.Header;
    const resource = {
      ...stack(PlatformType.Docker),
      platformId: 'platform',
      stackSource: StackSource.Host,
      imported: true,
      hasApplied: false,
      controlState: ResourceControlState.Idle,
      capabilities: { canRead: true, canWrite: true, canExecute: true, canApply: false } as StackView['capabilities'],
    };
    const requests: unknown[] = [];
    server.use(
      http.post('*/api/v1/stacks/:action', async ({ params, request }) => {
        requests.push([params.action, await request.json()]);
        return HttpResponse.json({});
      }),
    );
    const { user, rerender } = renderCitadel(
      <ActionButtons resource={{ ...resource, status: StackReleaseStatus.Stopped }} />,
    );
    const button = (name: string) => screen.getByRole('button', { name });
    expect(button('Deploy')).toBeDisabled();
    expect(button('Stop')).toBeDisabled();
    await user.click(button('Start'));
    await waitFor(() => expect(requests).toEqual([['start', [resource.id]]]));

    rerender(<ActionButtons resource={resource} />);
    expect(button('Start')).toBeDisabled();
    await user.click(button('Stop'));
    await waitFor(() =>
      expect(requests).toEqual([
        ['start', [resource.id]],
        ['stop', [resource.id]],
      ]),
    );
  });

  it('requires Execute on every selected Stack for bulk controls', () => {
    const resource = (canExecute: boolean) => ({
      ...stack(PlatformType.Docker),
      id: canExecute ? 'executor' : 'writer',
      capabilities: { canWrite: true, canExecute } as StackView['capabilities'],
    });
    const selections = [resource(true), resource(false)];
    const { rerender } = renderCitadel(<StackGroupActions.stop resources={selections} />);
    expect(screen.getByRole('button', { name: 'Stop' })).toBeDisabled();
    rerender(<StackGroupActions.stop resources={[selections[0]]} />);
    expect(screen.getByRole('button', { name: 'Stop' })).toBeEnabled();
  });

  it.each([undefined, StackGitChange.MissingConfiguration])(
    'keeps image updates accessible alongside Git comparisons (%s)',
    async (change) => {
      const SubHeader = StackFormComponents.EditForm!.SubHeader!;
      const state = {
        serviceName: 'proxy',
        imageName: 'nginx:latest',
        lastCheckedAt: '2026-09-10T12:00:00Z',
        currentDigest: 'sha256:applied',
        remoteDigest: 'sha256:available',
        updateAvailable: true,
        imageDetails: [
          { os: 'linux', architecture: 'amd64', currentVersion: '1.8.4', availableVersion: '1.9.0', rebuilt: false },
        ],
      };
      const resource: StackView = {
        ...stack(PlatformType.Docker),
        status: StackReleaseStatus.Healthy,
        stackSource: StackSource.Git,
        capabilities: { canRead: true, canApply: false } as StackView['capabilities'],
        source: { sourceType: StackSource.Git, gitRepositoryId: 'repo', resolvedCommitSha: 'deployed' },
        stackUpdateState: {
          $type: 'Git',
          recreateStackOnNewImageState: { autoUpdateStates: [state] },
          recreateStackOnNewCommitState: {
            currentCommitSha: 'deployed',
            remoteCommitSha: 'available',
            change,
            lastCheckedAt: '',
          },
        },
      };
      const { user, rerender } = renderCitadel(<SubHeader resource={resource} />);
      expect(screen.getByRole('button', { name: 'View changes' })).toBeVisible();
      expect(screen.queryByText('Redeploy')).toBeNull();
      expect(screen.queryByText('1.8.4 → 1.9.0')).toBeNull();
      await user.click(screen.getByRole('button', { name: '1 image update' }));
      expect(screen.getByText('1.8.4 → 1.9.0')).toBeVisible();
      await user.click(screen.getByRole('button', { name: 'Image details' }));
      expect(screen.getByText(/Last successful check/)).toBeVisible();
      rerender(
        <SubHeader resource={{ ...resource, source: { ...resource.source!, resolvedCommitSha: 'available' } }} />,
      );
      expect(screen.getByText('proxy')).toBeVisible();
      expect(screen.getByText('nginx:latest')).toBeVisible();
      expect(screen.getByText('1.8.4 → 1.9.0')).toBeVisible();
      expect(screen.queryByText(/Click Redeploy/)).toBeNull();
    },
  );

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

  it.each([StackSource.Host, StackSource.Git, StackSource.WebEditor])(
    'directs an unbound %s Stack to Bindings and disables Deploy',
    (stackSource) => {
      useReadMock.mockReturnValue({
        data: {
          data: { id: 'person', authentication: { isSharedAccount: false }, authorization: { isAdministrator: true } },
        },
        error: undefined,
      });
      const Actions = StackFormComponents.EditForm!.Header.ActionButtons;
      const SubHeader = StackFormComponents.EditForm!.SubHeader!;
      const resource = {
        ...stack(PlatformType.Docker),
        stackSource,
        platformId: 'p',
        hasApplied: false,
        status: StackReleaseStatus.Created,
        needsSopsCredential: true,
        capabilities: {
          canRead: true,
          canApply: true,
          canWrite: true,
          canViewResourceBindings: true,
          canRevealPrivateEnvFiles: true,
        },
      } as StackView;
      renderCitadel(
        <>
          <Actions resource={resource} />
          <SubHeader resource={resource} />
        </>,
      );
      const deploy = screen.getByRole('button', { name: 'Deploy' });
      expect(deploy).toBeDisabled();
      expect(deploy).not.toHaveClass('motion-safe:animate-pending-action');
      expect(screen.getByText('SOPS credential required')).toBeVisible();
      expect(screen.getByRole('link', { name: 'Configure binding' })).toHaveAttribute('href', '/#bindings');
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
      const resource = {
        ...stack(PlatformType.Docker),
        status,
        hasApplied: false,
        imported: true,
        hasPendingDesiredChanges: false,
      };
      const { rerender } = renderCitadel(<Actions resource={resource} />);
      const deploy = () => screen.getByRole('button', { name: 'Deploy' });
      expect(deploy()).toHaveAttribute('data-variant', 'outline');
      expect(deploy()).not.toHaveClass('motion-safe:animate-pending-action');
      rerender(<Actions resource={{ ...resource, hasPendingDesiredChanges: true }} />);
      expect(deploy()).toHaveClass('motion-safe:animate-pending-action');
      rerender(<Actions resource={{ ...resource, imported: false, hasApplied: true }} />);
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

  it.each([PlatformType.DockerSwarm, PlatformType.Docker])('emphasizes image updates on %s', (type) => {
    const ActionButtons = StackFormComponents.EditForm!.Header.ActionButtons;
    const stackSource = type === PlatformType.Docker ? StackSource.Host : StackSource.WebEditor;
    const resource = { ...stack(type), platformId: 'platform', name: 'web', stackSource };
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

  function previewSettings(previous: object | null, deployed: object, index = 0, privateFiles = false) {
    const release = {
      id: 'release',
      platformId: 'platform',
      version: previous ? '2' : '1',
      createdAt: '2026-01-01T00:00:00Z',
      status: StackReleaseStatus.Healthy,
      spec: deployed,
    } as StackReleaseView;
    const releases = [release];
    if (previous) releases.push({ ...release, id: 'older', version: '1', spec: previous } as StackReleaseView);
    useReadMock.mockReturnValue({ data: { data: { releases } }, error: undefined });
    const resource = {
      ...stack(PlatformType.Docker),
      platformId: release.platformId,
      currentStackReleaseId: release.id,
      stackSource: release.spec.$type,
      spec: { $type: release.spec.$type, projectName: 'unapplied-draft' },
      capabilities: {
        canViewReleases: true,
        canWrite: true,
        canViewResourceBindings: true,
        canRevealPrivateEnvFiles: privateFiles,
      },
    } as StackView;
    renderCitadel(<Releases resource={resource} />);
    fireEvent.click(screen.getAllByTitle('Preview Config')[index]);
  }

  it('shows a snapshot for the first deployment even with a pending draft', () => {
    previewSettings(null, { $type: 'WebEditor', composeFile: 'services: {}' });
    expect(screen.getByLabelText('Configuration snapshot')).toHaveTextContent('services: {}');
    expect(screen.queryByTestId('saved')).toBeNull();
    expect(screen.queryByText(/unapplied-draft/)).toBeNull();
  });

  it('compares the current deployment on the left with an older rollback target on the right', () => {
    previewSettings(
      { $type: 'WebEditor', composeFile: 'older-text' },
      { $type: 'WebEditor', composeFile: 'current-text' },
      1,
    );
    expect(screen.getByLabelText('Release v2 → Release v1')).toBeVisible();
    expect(screen.getByTestId('saved')).toHaveTextContent('current-text');
    expect(screen.getByTestId('release')).toHaveTextContent('older-text');
  });

  it.each([
    [0, 'Release v1 → Release v2'],
    [1, 'Release v2 → Release v1'],
  ] as const)('still compares successful releases after a failed deployment (row %i)', (index, title) => {
    const releases = ['2', '1'].map(
      (version) =>
        ({
          id: version,
          version,
          status: StackReleaseStatus.Healthy,
          createdAt: '2026-01-01T00:00:00Z',
          spec: { $type: 'WebEditor', composeFile: 'services: {}' },
        }) as StackReleaseView,
    );
    useReadMock.mockReturnValue({ data: { data: { releases } }, error: undefined });
    renderCitadel(
      <Releases
        resource={{ ...stack(PlatformType.Docker), currentStackReleaseId: 'failed', status: StackReleaseStatus.Failed }}
      />,
    );
    fireEvent.click(screen.getAllByTitle('Preview Config')[index]);
    expect(screen.getByLabelText(title)).toBeVisible();
    expect(screen.queryByText('Current')).toBeNull();
    expect(screen.queryByText(/current deployment/i)).toBeNull();
  });

  it.each([false, true])(
    'copies the recorded Git revision and groups paths in the preview (mobile %s)',
    async (mobile) => {
      const viewportSpy = vi.spyOn(viewport, 'useIsMobile').mockReturnValue(mobile);
      try {
        const sha = 'e5d7c2ee2344' + 'a'.repeat(28);
        const release = {
          id: 'release',
          version: '1',
          status: StackReleaseStatus.Healthy,
          createdAt: '2026-01-01T00:00:00Z',
          spec: { $type: 'Git', gitRepoId: 'repo', branch: 'main' },
          source: {
            sourceType: StackSource.Git,
            gitRepositoryId: 'repo',
            branch: 'main',
            resolvedCommitSha: sha,
            workingDirectory: 'voting-app',
            composePaths: ['voting-app/compose.yaml'],
            envFilePaths: ['voting-app/.env'],
            watchPaths: ['shared/**'],
          },
        } as StackReleaseView;
        useReadMock.mockReturnValue({ data: { data: { releases: [release] } }, error: undefined });
        const { user } = renderCitadel(
          <Releases resource={{ ...stack(PlatformType.Docker), stackSource: StackSource.Git }} />,
        );
        if (mobile) {
          expect(screen.getByTitle('Preview Config')).toBeVisible();
          expect(screen.getByRole('button', { name: 'Rollback' })).toBeVisible();
          await user.click(screen.getByRole('button', { name: 'Show row details' }));
        }
        expect(screen.getByText('main')).toBeVisible();
        expect(screen.getByText('voting-app')).toBeVisible();
        expect(screen.queryByText(/Git repository|1 compose|1 watch/)).toBeNull();
        expect(screen.getByText('e5d7c2ee2344')).toHaveAttribute('title', sha);
        await user.click(screen.getByRole('button', { name: 'Copy commit SHA for v1' }));
        expect(await navigator.clipboard.readText()).toBe(sha);
        await user.click(screen.getByTitle('Preview Config'));
        for (const [label, path] of [
          ['Compose files', 'voting-app/compose.yaml'],
          ['Environment files', 'voting-app/.env'],
          ['Watch paths', 'shared/**'],
        ]) {
          expect(screen.getByText(label).nextElementSibling).toHaveTextContent(path);
        }
      } finally {
        viewportSpy.mockRestore();
      }
    },
  );

  it('compares recorded Git commits when the branch stays the same', () => {
    const releases = ['b', 'a'].map(
      (sha, index) =>
        ({
          id: sha,
          version: String(2 - index),
          status: StackReleaseStatus.Healthy,
          createdAt: '2026-01-01T00:00:00Z',
          spec: { $type: 'Git', gitRepoId: 'repo', branch: 'main' },
          source: { sourceType: StackSource.Git, gitRepositoryId: 'repo', resolvedCommitSha: sha.repeat(40) },
        }) as StackReleaseView,
    );
    useReadMock.mockReturnValue({ data: { data: { releases } }, error: undefined });
    renderCitadel(<Releases resource={{ ...stack(PlatformType.Docker), currentStackReleaseId: 'b' }} />);
    fireEvent.click(screen.getAllByTitle('Preview Config')[0]);
    expect(screen.getByTestId('saved')).toHaveTextContent('a'.repeat(40));
    expect(screen.getByTestId('release')).toHaveTextContent('b'.repeat(40));
  });

  it('compares original Host text one file at a time without the live draft', async () => {
    const requests: unknown[] = [];
    server.use(
      http.post('*/api/v1/stacks/:id/releases/host-files', async ({ request }) => {
        const body = (await request.json()) as { path?: string };
        requests.push(body);
        return HttpResponse.json([
          {
            path: 'compose.yaml',
            role: 'compose',
            changed: true,
            ...(!body.path && { original: 'services: {}', content: '# comment\nservices: {}' }),
          },
          {
            path: '.env',
            role: 'project',
            changed: true,
            ...(body.path === '.env' && { original: 'KEY=old', content: 'KEY=new' }),
          },
        ]);
      }),
    );
    previewSettings({ $type: 'Host', revision: 'a' }, { $type: 'Host', revision: 'b' }, 0, true);
    expect(await screen.findByTestId('release')).toHaveTextContent('# comment services: {}');
    expect(screen.getByTestId('saved')).toHaveTextContent('services: {}');
    fireEvent.click(screen.getByRole('button', { name: '.env' }));
    expect(await screen.findByTestId('release')).toHaveTextContent('KEY=new');
    expect(screen.getByTestId('saved')).toHaveTextContent('KEY=old');
    fireEvent.click(screen.getByRole('button', { name: 'Configuration' }));
    expect(screen.getByTestId('release')).toHaveTextContent('revision: b');
    expect(screen.queryByText(/KEY=/)).toBeNull();
    const pair = { platformId: 'platform', releaseId: 'release', baseReleaseId: 'older' };
    expect(requests).toEqual([pair, { ...pair, path: '.env' }]);
  });

  it('shows a single Host file snapshot with no comparison release', async () => {
    server.use(
      http.post('*/api/v1/stacks/:id/releases/host-files', () =>
        HttpResponse.json([{ path: 'compose.yaml', role: 'compose', changed: false, content: 'services: {}' }]),
      ),
    );
    previewSettings(null, { $type: 'Host' }, 0, true);
    expect(await screen.findByText('services: {}')).toBeVisible();
    expect(screen.queryByTestId('saved')).toBeNull();
  });

  it('opens the configuration tab for settings-only Host updates', async () => {
    server.use(
      http.post('*/api/v1/stacks/:id/releases/host-files', () =>
        HttpResponse.json([{ path: 'compose.yaml', role: 'compose', changed: false }]),
      ),
    );
    previewSettings({ $type: 'Host', projectName: 'old' }, { $type: 'Host', projectName: 'new' }, 0, true);
    expect(await screen.findByTestId('release')).toHaveTextContent('projectName: new');
    expect(screen.getByRole('button', { name: 'Configuration' })).toHaveAttribute('aria-pressed', 'true');
  });

  it('keeps configuration visible when private Host files cannot be opened', async () => {
    server.use(http.post('*/api/v1/stacks/:id/releases/host-files', () => new HttpResponse(null, { status: 403 })));
    previewSettings({ $type: 'Host', revision: 'a' }, { $type: 'Host', revision: 'b' }, 0, true);
    expect(await screen.findByText(/Could not open release files/)).toBeVisible();
    expect(screen.getByTestId('saved')).toHaveTextContent('revision: a');
  });

  it.each([
    { $type: 'Host', host: { directory: '/apps', composePaths: ['compose.yaml'] }, revision: 'abc' },
    { $type: 'Git', gitRepoId: 'repo', branch: 'main', composePaths: ['base.yml', 'override.yml'] },
    { $type: 'WebEditor', composeFile: '# comment\nservices: {}' },
  ])('ignores object order and live state in the $type release preview', (spec) => {
    const saved = {
      ...spec,
      preDeploy: { commands: ['echo hello'], path: '/apps' },
      ...(spec.$type === 'Host' && {
        applied: true,
        changedFiles: ['compose.yaml'],
        needsContainerReview: true,
        sourceProblem: 'Live warning',
      }),
    };
    const deployed = {
      preDeploy: { path: '/apps', commands: ['echo hello'] },
      ...Object.fromEntries(Object.entries(spec).reverse()),
      ...(spec.$type === 'Host' && {
        applied: false,
        changedFiles: [],
        needsContainerReview: false,
        sourceProblem: null,
      }),
    };
    previewSettings(saved, deployed);
    const config = screen.getByTestId('release');
    expect(config).toHaveTextContent('echo hello');
    expect(config).not.toHaveTextContent(/changedFiles|sourceProblem|needsContainerReview|applied:/);
    expect(screen.getByTestId('saved').textContent).toEqual(config.textContent);
    if (spec.$type === 'Host') expect(screen.getByText(/Private file access/)).toBeVisible();
  });

  it.each([
    ['Host', { revision: 'new' }, { revision: 'previous' }, 'new', 'previous'],
    [
      'Git',
      { composePaths: ['base.yml', 'last.yml'] },
      { composePaths: ['last.yml', 'base.yml'] },
      'base.yml - last.yml',
      'last.yml - base.yml',
    ],
    ['WebEditor', { composeFile: '# added\nservices: {}' }, { composeFile: 'services: {}' }, '# added', 'services: {}'],
  ] as const)(
    'preserves actual %s changes and labels the comparison direction',
    (source, saved, deployed, left, right) => {
      previewSettings({ $type: source, ...saved }, { $type: source, ...deployed });
      expect(screen.getByLabelText('Release v1 → Release v2')).toBeVisible();
      expect(screen.getByTestId('saved')).toHaveTextContent(left);
      expect(screen.getByTestId('release')).toHaveTextContent(right);
    },
  );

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
      renderCitadel(
        <Releases
          resource={{ ...stack(PlatformType.Docker), stackSource: source, currentStackReleaseId: 'current' }}
        />,
      );
      expect(!!screen.queryByRole('columnheader', { name: 'Commit' })).toBe(source === StackSource.Git);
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
