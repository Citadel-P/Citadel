import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  ContainerStateStatus,
  DeploymentStatus,
  DeploymentView,
  PlatformStatus,
  ResourceControlState,
} from '@/api/generated/api.types';
import { DeploymentFormComponents } from './index';

const mocks = vi.hoisted(() => ({ read: vi.fn(), live: vi.fn() }));
vi.mock('@/lib/hooks', async (original) => ({
  ...(await original<typeof import('@/lib/hooks')>()),
  useRead: mocks.read,
}));
vi.mock('@/features/docker-resources/containers/hooks/useContainerInfoGroup', () => ({
  useContainerInfoGroup: mocks.live,
}));
vi.mock('@/features/docker-resources/containers/container-info/container-info-table', () => ({
  DeploymentContainerInfoTable: ({ summary }: any) => <div>Metadata: {summary.containerId}</div>,
}));
vi.mock('@/features/docker-resources/containers/container-info/container-logs', () => ({
  DeploymentLogs: () => <div>Container logs</div>,
}));
vi.mock('@/features/docker-resources/containers/container-info/container-inspect', () => ({
  DeploymentInspect: () => <div>Container inspection</div>,
}));
vi.mock('@/features/docker-resources/containers/container-info/container-exec', () => ({
  DeploymentExec: () => <div>Container terminal</div>,
}));
vi.mock('@/features/docker-resources/containers/container-info/container-stats', () => ({
  DeploymentStats: () => <div>Retained statistics</div>,
}));

const tab = DeploymentFormComponents.EditForm!.Tabs!.find((tab) => tab.label === 'Container')!;
const Content = tab.Content;
const deployment = {
  id: 'deployment-id',
  platformId: 'platform-id',
  containerId: 'persisted-container-id',
  dockerContainerId: 'abcdef1234567890',
  status: DeploymentStatus.Degraded,
  platformStatus: PlatformStatus.Online,
  controlState: ResourceControlState.Idle,
  capabilities: { canRead: true, canViewLogs: true, canInspect: true, canOpenTerminal: true },
} as DeploymentView;

function readResult(state = ContainerStateStatus.Running) {
  return {
    data: {
      data: { containerId: deployment.dockerContainerId, platformId: deployment.platformId, state, capabilities: null },
    },
    isLoading: false,
    isFetching: false,
    error: null,
  };
}

const viewSelector = () => screen.getByRole('combobox', { name: 'Container view' });

async function openViews(user = userEvent.setup()) {
  await user.click(viewSelector());
}

const viewOption = (name: string) => screen.getByRole('option', { name });

beforeEach(() => {
  mocks.read.mockReturnValue(readResult());
  mocks.live.mockReturnValue({});
});

describe('Deployment diagnostics', () => {
  it('keeps a degraded Deployment accessible using workload permissions', async () => {
    const user = userEvent.setup();
    expect(tab.disabled).toBeUndefined();
    render(<Content resource={deployment} />);
    expect(screen.getByText('Container logs')).toBeInTheDocument();
    expect(screen.queryByText('Container inspection')).not.toBeInTheDocument();
    await openViews(user);
    expect(viewOption('Inspect')).not.toHaveAttribute('aria-disabled', 'true');
    expect(viewOption('Terminal')).not.toHaveAttribute('aria-disabled', 'true');
    expect(mocks.read).toHaveBeenCalledWith('getDeploymentContainerInfo', { id: deployment.id }, { enabled: true });
    expect(mocks.live).toHaveBeenCalledWith(undefined, undefined);
    await user.click(viewOption('Inspect'));
    expect(viewSelector()).toHaveTextContent('Inspect');
    expect(screen.getByText('Container inspection')).toBeInTheDocument();
    expect(screen.queryByText('Container logs')).not.toBeInTheDocument();
  });

  it.each([ContainerStateStatus.Exited, ContainerStateStatus.Paused, ContainerStateStatus.Restarting])(
    'keeps logs and inspect accessible for %s but prevents terminal access',
    async (state) => {
      mocks.read.mockReturnValue(readResult(state));
      render(<Content resource={{ ...deployment, status: DeploymentStatus.Healthy }} />);
      await openViews();
      expect(viewOption('Logs')).not.toHaveAttribute('aria-disabled', 'true');
      expect(viewOption('Inspect')).not.toHaveAttribute('aria-disabled', 'true');
      expect(viewOption('Terminal')).toHaveAttribute('aria-disabled', 'true');
    },
  );

  it('shows retained statistics while offline and disables live actions', async () => {
    render(<Content resource={{ ...deployment, platformStatus: PlatformStatus.Offline }} />);
    expect(screen.getByText('Live diagnostics unavailable')).toBeInTheDocument();
    expect(screen.getByText('Retained statistics')).toBeInTheDocument();
    await openViews();
    expect(viewOption('Terminal')).toHaveAttribute('aria-disabled', 'true');
    expect(viewOption('Logs')).toHaveAttribute('aria-disabled', 'true');
  });

  it('distinguishes never deployed from missing runtime data', () => {
    const { rerender } = render(
      <Content resource={{ ...deployment, status: DeploymentStatus.Created, dockerContainerId: null }} />,
    );
    expect(screen.getByText('Not deployed')).toBeInTheDocument();
    rerender(<Content resource={{ ...deployment, dockerContainerId: null }} />);
    expect(screen.getByText('Container unavailable')).toBeInTheDocument();
  });

  it('does not reuse metadata or enable the terminal for a replacement container', async () => {
    const { rerender } = render(<Content resource={deployment} />);
    rerender(<Content resource={{ ...deployment, dockerContainerId: 'replacement-id' }} />);
    expect(screen.queryByText(`Metadata: ${deployment.dockerContainerId}`)).not.toBeInTheDocument();
    await openViews();
    expect(viewOption('Terminal')).toHaveAttribute('aria-disabled', 'true');
  });

  it('removes cached metadata after permission denial', () => {
    mocks.read.mockReturnValue({ ...readResult(), error: { status: 403 } });
    render(<Content resource={deployment} />);
    expect(screen.getByText(/do not have permission/)).toBeInTheDocument();
    expect(screen.queryByRole('combobox', { name: 'Container view' })).not.toBeInTheDocument();
    expect(screen.queryByText(/Metadata:/)).not.toBeInTheDocument();
  });

  it('keeps statistics available when the linked container has been removed', async () => {
    mocks.read.mockReturnValue({ ...readResult(), error: { status: 404 } });
    render(<Content resource={deployment} />);
    expect(screen.getByText('Retained statistics')).toBeInTheDocument();
    expect(screen.queryByText(/Metadata:/)).not.toBeInTheDocument();
    await openViews();
    expect(viewOption('Terminal')).toHaveAttribute('aria-disabled', 'true');
  });

  it('lets logs and inspect report their own availability after a metadata failure', async () => {
    mocks.read.mockReturnValue({ ...readResult(), error: { status: 500 } });
    render(<Content resource={deployment} />);
    await openViews();
    expect(viewOption('Logs')).not.toHaveAttribute('aria-disabled', 'true');
    expect(viewOption('Inspect')).not.toHaveAttribute('aria-disabled', 'true');
    expect(viewOption('Terminal')).toHaveAttribute('aria-disabled', 'true');
  });

  it('disables the terminal during Deployment operations', async () => {
    render(<Content resource={{ ...deployment, controlState: ResourceControlState.Processing }} />);
    await openViews();
    expect(viewOption('Terminal')).toHaveAttribute('aria-disabled', 'true');
    expect(viewOption('Logs')).not.toHaveAttribute('aria-disabled', 'true');
  });

  it('uses the persisted container identity and rejects stale live state', async () => {
    const result = readResult();
    mocks.read.mockReturnValue({ ...result, data: { data: { ...result.data.data, capabilities: { canRead: true } } } });
    mocks.live.mockReturnValue({
      containerInfo: {
        id: deployment.dockerContainerId,
        state: ContainerStateStatus.Running,
        projectionStaleSince: 123,
        platformId: deployment.platformId,
      },
    });
    render(<Content resource={deployment} />);
    expect(mocks.live).toHaveBeenCalledWith(deployment.containerId, deployment.platformId);
    await openViews();
    expect(viewOption('Terminal')).toHaveAttribute('aria-disabled', 'true');
  });

  it('preserves separate diagnostic permissions', async () => {
    render(
      <Content
        resource={{
          ...deployment,
          capabilities: { ...deployment.capabilities!, canOpenTerminal: false, canViewLogs: false, canInspect: false },
        }}
      />,
    );
    expect(screen.getByText('Retained statistics')).toBeInTheDocument();
    await openViews();
    expect(viewOption('Terminal')).toHaveAttribute('aria-disabled', 'true');
    expect(viewOption('Logs')).toHaveAttribute('aria-disabled', 'true');
    expect(viewOption('Inspect')).toHaveAttribute('aria-disabled', 'true');
  });
});
