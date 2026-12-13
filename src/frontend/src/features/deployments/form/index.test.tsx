vi.mock('@/lib/use-profile-date-time', () => ({ useProfileDateTimeFormatter: () => String }));

import { render, screen, within } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import {
  ActivityEventType,
  ActivityResourceType,
  ActivityStatus,
  AutoUpdateStatus,
  DeploymentStatus,
  DeploymentView,
  LatestActivityView,
  PlatformStatus,
  UpdateBehavior,
} from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { DeploymentForm } from './form';
import { DeploymentFormComponents } from './index';

const SubHeader = DeploymentFormComponents.EditForm!.SubHeader!;
const message = 'Deployment runtime is unavailable: Docker returned invalid JSON';
const failedApply: LatestActivityView = {
  id: 'failed-apply',
  resourceType: ActivityResourceType.Deployment,
  eventType: ActivityEventType.DeploymentApplied,
  status: ActivityStatus.Failure,
  createdAt: '2026-09-19T22:40:23Z',
  info: {
    $type: 'DeploymentApplied',
    deployment: null,
    result: { message },
  },
};

function deployment(status: DeploymentStatus, activity = failedApply) {
  return {
    status,
    latestActivityView: activity,
    dockerContainerId: 'container-id',
    platformStatus: PlatformStatus.Online,
    spec: { updateBehavior: UpdateBehavior.Disabled },
  } as DeploymentView;
}

it('puts Environment before Configuration Files and Auto Update', () => {
  renderCitadel(<DeploymentForm mode="add" />, { route: '/deployments/add' });
  const navigation = screen.getByRole('navigation', { name: 'Form sections' });
  const sections = within(navigation)
    .getAllByRole('link')
    .map((link) => link.textContent);
  expect(sections.slice(1, 8)).toEqual([
    'Platform',
    'Image',
    'Networks',
    'Volumes',
    'Environment',
    'Configuration Files',
    'Auto Update',
  ]);
});

it('emphasizes Redeploy while an image update is available', () => {
  const ActionButtons = DeploymentFormComponents.EditForm!.Header.ActionButtons;
  const resource = { ...deployment(DeploymentStatus.Healthy), name: 'web' };
  const { rerender } = renderCitadel(<ActionButtons resource={resource} />);
  const redeploy = () => screen.getByRole('button', { name: 'Redeploy' });
  expect(redeploy()).toHaveAttribute('data-variant', 'outline');

  const autoUpdateState = { status: AutoUpdateStatus.UpdateAvailable, lastCheckedAt: failedApply.createdAt };
  rerender(<ActionButtons resource={{ ...resource, autoUpdateState }} />);
  expect(redeploy()).toHaveAttribute('data-variant', 'default');

  rerender(
    <ActionButtons
      resource={{ ...resource, autoUpdateState: { ...autoUpdateState, status: AutoUpdateStatus.UpToDate } }}
    />,
  );
  expect(redeploy()).toHaveAttribute('data-variant', 'outline');
});

it('highlights saved configuration on load and clears the hint when applied or reverted', async () => {
  const Actions = DeploymentFormComponents.EditForm!.Header.ActionButtons;
  const resource = { ...deployment(DeploymentStatus.Healthy), name: 'web', hasPendingDesiredChanges: true };
  const { user, rerender } = renderCitadel(<Actions resource={resource} />);
  const button = () => screen.getByRole('button', { name: 'Redeploy' });
  expect(button()).toHaveAttribute('data-variant', 'default');
  await user.hover(button());
  expect(await screen.findByRole('tooltip')).toHaveTextContent('Redeploy to apply changes');
  await user.unhover(button());
  rerender(<Actions resource={{ ...resource, status: DeploymentStatus.Applying }} />);
  expect(button()).toBeDisabled();
  expect(button()).toHaveAttribute('aria-busy', 'true');
  rerender(<Actions resource={{ ...resource, hasPendingDesiredChanges: false }} />);
  expect(button()).toHaveAttribute('data-variant', 'outline');
});

describe('deployment activity header', () => {
  it.each([null, { ...failedApply, status: ActivityStatus.Success }])(
    'explains a missing container independently of activity history',
    (latestActivityView) => {
      const resource = {
        ...deployment(DeploymentStatus.Degraded),
        dockerContainerId: null,
        latestActivityView,
      } as DeploymentView;
      const { rerender } = render(<SubHeader resource={resource} />);
      expect(screen.getByText('Container missing')).toBeInTheDocument();
      expect(screen.getByText(/No container is currently linked/)).toBeInTheDocument();
      rerender(
        <SubHeader resource={{ ...resource, status: DeploymentStatus.Healthy, dockerContainerId: 'new-container' }} />,
      );
      expect(screen.queryByText('Container missing')).not.toBeInTheDocument();
    },
  );

  it('reports an offline platform without claiming its container was removed', () => {
    render(
      <SubHeader
        resource={{
          ...deployment(DeploymentStatus.Degraded),
          dockerContainerId: null,
          platformStatus: PlatformStatus.Offline,
        }}
      />,
    );
    expect(screen.getByText('Platform unavailable')).toBeInTheDocument();
    expect(screen.queryByText('Container missing')).not.toBeInTheDocument();
  });

  it.each([DeploymentStatus.Created, DeploymentStatus.Stopped, DeploymentStatus.Healthy])(
    'does not report a missing container for a %s deployment',
    (status) => {
      render(<SubHeader resource={{ ...deployment(status), dockerContainerId: null, latestActivityView: null }} />);
      expect(screen.queryByText('Container missing')).not.toBeInTheDocument();
    },
  );

  it('distinguishes a healthy runtime from a previous failed apply', () => {
    render(<SubHeader resource={deployment(DeploymentStatus.Healthy)} />);
    expect(screen.getByText('Previous deployment attempt failed')).toBeInTheDocument();
    expect(screen.getByText(/container is currently healthy/)).toBeInTheDocument();
    expect(screen.queryByText(message)).not.toBeInTheDocument();
  });

  it('keeps the operation failure detail visible for a degraded deployment', () => {
    render(<SubHeader resource={deployment(DeploymentStatus.Degraded)} />);
    expect(screen.getByText('Last operation failed')).toBeInTheDocument();
    expect(screen.getByText(message)).toBeInTheDocument();
  });

  it('distinguishes an operation policy warning from a runtime check', () => {
    const activity: LatestActivityView = {
      ...failedApply,
      eventType: ActivityEventType.DeploymentPolicyEvaluated,
      status: ActivityStatus.Warning,
      info: {
        $type: 'DeploymentPolicyEvaluated',
        action: 'Start',
        operation_id: 'start',
        revision: 3,
        findings: ['Enable no-new-privileges.'],
      },
    };
    render(<SubHeader resource={deployment(DeploymentStatus.Healthy, activity)} />);
    expect(screen.getByText('Last operation warning')).toBeVisible();
    expect(screen.getByText(/1 policy finding/)).toBeVisible();
    expect(screen.queryByText('Runtime security check')).not.toBeInTheDocument();
  });

  it('removes a stale degradation warning after runtime recovery', () => {
    const activity: LatestActivityView = {
      ...failedApply,
      eventType: ActivityEventType.DeploymentDegraded,
      status: ActivityStatus.Warning,
      info: { $type: 'DeploymentDegraded', reason: 'Container stopped' },
    };
    const { rerender } = render(<SubHeader resource={deployment(DeploymentStatus.Degraded, activity)} />);
    expect(screen.getAllByText('Container stopped')).toHaveLength(1);
    rerender(<SubHeader resource={deployment(DeploymentStatus.Healthy, activity)} />);
    expect(screen.queryByText('Container stopped')).not.toBeInTheDocument();
  });
});
