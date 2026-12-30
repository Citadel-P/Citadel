vi.mock('@/lib/use-profile-date-time', () => ({ useProfileDateTimeFormatter: () => String }));

import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { server } from '@/test/server';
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
  ResourceControlState,
  UpdateBehavior,
} from '@/api/generated/api.types';
import { renderCitadel, renderCitadelRoutes } from '@/test/render-citadel';
import { WorkloadProtectionsIndicator } from '@/features/platforms/forms/platform-security';
import { DeploymentForm } from './form';
import { ResourceDetailHeader } from '@/components/custom/resource-detail-header';
import { createPlatform } from '@/test/factories/resources';
import { PlatformInventoryContext } from '@/lib/context/app-context';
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

it('explains why adoption holds automatic deployment until a manual deployment succeeds', () => {
  const adopted = {
    ...deployment(DeploymentStatus.Healthy),
    adopted: true,
    spec: { updateBehavior: UpdateBehavior.AutoDeploy },
  } as DeploymentView;
  renderCitadel(<SubHeader resource={adopted} />);
  expect(screen.getByText('Automatic deployment paused')).toBeVisible();
});

it('puts Environment before Configuration Files and Auto Update', () => {
  renderCitadel(<DeploymentForm mode="add" />, { route: '/deployments/add' });
  const navigation = screen.getByRole('navigation', { name: 'Form sections' });
  const sections = within(navigation)
    .getAllByRole('link')
    .map((link) => link.textContent);
  const details = screen.getByRole('heading', { name: 'Details' }).closest('section')!;
  expect(within(details).getByRole('textbox', { name: 'Name' })).toBeVisible();
  const platform = screen.getByRole('combobox', { name: 'Platform' });
  expect(platform).toBeVisible();
  expect(details).not.toContainElement(platform);
  expect(platform.compareDocumentPosition(details)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  expect(sections.slice(0, 8)).toEqual([
    'Platform',
    'Details',
    'Image',
    'Networks',
    'Volumes',
    'Environment',
    'Configuration Files',
    'Auto Update',
  ]);
});

it('keeps the active section and sidebar in sync when focus moves between controls', async () => {
  const { user } = renderCitadel(<DeploymentForm mode="add" />, { route: '/deployments/add' });
  const details = screen.getByRole('link', { name: 'Details' });
  const image = screen.getByRole('link', { name: 'Image' });
  await user.click(screen.getByRole('textbox', { name: 'Name' }));
  expect(details).toHaveAttribute('aria-current', 'location');
  await user.click(screen.getByRole('radio', { name: 'External' }));
  expect(details).not.toHaveAttribute('aria-current');
  expect(image).toHaveAttribute('aria-current', 'location');
  expect(screen.getByRole('textbox', { name: 'Image Reference' }).closest('section')).toHaveAttribute(
    'data-form-section-current',
    'true',
  );
});

function mockLocalDeployment() {
  server.use(
    http.get('*/api/v1/deployments/web/_cfg', () =>
      HttpResponse.json({
        id: 'web',
        name: 'web',
        platformId: 'host',
        rowVersion: 1,
        spec: { image: { $type: 'Local', imageId: 'nginx' } },
      }),
    ),
    http.get('*/api/v1/lookup', () => HttpResponse.json([])),
    http.get('*/api/v1/buildProjects', () => HttpResponse.json({ projects: [] })),
    http.get('*/api/v1/license/entitlements', () => HttpResponse.json({ capabilities: [] })),
    http.get('*/api/v1/images/:platform/nginx/_ports', () => HttpResponse.json({ ports: [] })),
    http.get('*/api/v1/platforms/:platform/security/workloads/Deployment/:id', () => HttpResponse.json(null)),
  );
}

it('offers registry tracking during adoption and prefills the original image only after choosing External', async () => {
  mockLocalDeployment();
  server.use(
    http.get('*/api/v1/containers/container/adoption-draft', () =>
      HttpResponse.json({
        source: { id: 'container', name: '/web', platformId: 'host' },
        trackingImage: 'nginx:stable',
        draft: {
          name: 'web',
          platformId: 'host',
          spec: { image: { $type: 'Local', imageId: 'nginx' }, updateBehavior: UpdateBehavior.Disabled },
        },
        issues: [],
        previewFingerprint: 'preview',
      }),
    ),
  );
  const { user } = renderCitadel(<DeploymentForm mode="add" />, { route: '/deployments/add?adoptFrom=container' });
  expect(await screen.findByDisplayValue('web')).toBeVisible();
  expect(screen.queryByRole('textbox', { name: 'Image Reference' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('radio', { name: 'External' }));
  const image = screen.getByRole('textbox', { name: 'Image Reference' });
  expect(image).toHaveValue('nginx:stable');
  const autoUpdate = screen.getByRole('combobox', { name: 'Auto Update' });
  await user.click(autoUpdate);
  await user.click(screen.getByRole('option', { name: /^Notify Only/ }));
  expect(autoUpdate).toHaveTextContent('Notify Only');
  fireEvent.change(image, { target: { value: `nginx@sha256:${'a'.repeat(64)}` } });
  expect(autoUpdate).toHaveTextContent('Disabled');
  expect(autoUpdate).toBeDisabled();
});

it('keeps the fixed platform in the header and starts the edit form at Image', async () => {
  mockLocalDeployment();
  const Config = DeploymentFormComponents.EditForm!.Tabs![0].Content;
  const { Indicator, Footer } = DeploymentFormComponents.EditForm!.Header;
  const resource = { ...deployment(DeploymentStatus.Healthy), id: 'web', platformId: 'host', platformName: 'edge-01' };
  const platforms = [createPlatform({ id: 'host', name: 'edge-01' })];
  const { user } = renderCitadelRoutes(
    [
      {
        path: '/deployments/edit/:id',
        element: (
          <PlatformInventoryContext value={{ platforms, platformsLive: true, isLoading: false }}>
            <ResourceDetailHeader icon={null} actions={null} footer={Footer && <Footer resource={resource} />}>
              <Indicator resource={resource} />
            </ResourceDetailHeader>
            <Config resource={resource} />
          </PlatformInventoryContext>
        ),
      },
    ],
    {
      route: '/deployments/edit/web',
    },
  );
  const platformLink = () => screen.getByRole('link', { name: 'edge-01' });
  expect(platformLink()).toHaveAttribute('href', '/platforms/edit/host');
  expect(screen.getByRole('img', { name: 'Online' })).toBeVisible();
  expect(screen.queryByRole('combobox', { name: 'Platform' })).toBeNull();
  expect(screen.queryByRole('heading', { name: 'Platform' })).toBeNull();
  const navigation = screen.getByRole('navigation', { name: 'Form sections' });
  expect(within(navigation).getAllByRole('link')[0]).toHaveTextContent('Image');
  const section = (await screen.findByRole('heading', { name: /^Image\s*\*$/ })).closest('section')!;
  section.animate = vi.fn();
  await user.click(within(navigation).getByRole('link', { name: 'Image' }));
  expect(section.scrollIntoView).toHaveBeenCalled();
  expect(section.animate).toHaveBeenCalledWith(
    [expect.objectContaining({ backgroundColor: expect.any(String) })],
    expect.anything(),
  );
  await user.click(screen.getByRole('button', { name: 'Collapse resource header' }));
  expect(platformLink()).toBeVisible();
  expect(screen.queryByRole('definition')).toBeNull();
});

it('uses the Image heading for the source selector and keeps its edit marker when Build adds a switch', async () => {
  mockLocalDeployment();
  const { user } = renderCitadelRoutes([{ path: '/deployments/edit/:id', element: <DeploymentForm mode="edit" /> }], {
    route: '/deployments/edit/web',
  });
  const heading = await screen.findByRole('heading', { name: /^Image\s*\*$/ });
  const image = heading.closest('section')!;
  const source = within(image).getByRole('radiogroup', { name: 'Image Source' });
  expect(within(image).queryByText('Image Source')).toBeNull();
  await user.click(within(source).getByRole('radio', { name: 'Build' }));
  expect(within(image).getByText('Redeploy On Build')).toBeVisible();
  const marker = within(image).getByText('Edited');
  expect(heading.parentElement).toContainElement(marker);
});

it('scrolls a security settings link to the group containing both Deployment protections', async () => {
  const original = window.location.href;
  const path = '/deployments/edit/web?section=security#config';
  const scroll = vi.mocked(Element.prototype.scrollIntoView).mockClear();
  mockLocalDeployment();
  try {
    window.history.replaceState(null, '', path);
    renderCitadelRoutes([{ path: '/deployments/edit/:id', element: <DeploymentForm mode="edit" /> }], { route: path });
    const group = (await screen.findByText('Prevent privilege escalation')).closest('#security');
    expect(group).toContainElement(screen.getByText('Cgroup namespace'));
    await waitFor(() => expect(scroll.mock.contexts).toContain(group));
  } finally {
    window.history.replaceState(null, '', original);
  }
});

it('restores a port edit and handles a live save notification before the PATCH response', async () => {
  const id = '019f0000-0000-7000-8000-000000000010';
  const config = {
    id,
    name: 'web',
    platformId: '019f0000-0000-7000-8000-000000000011',
    rowVersion: 11,
    spec: { image: { $type: 'Local', imageId: 'nginx' }, networks: ['bridge'], ports: ['8085:8080'] },
  };
  server.use(
    http.get(`http://localhost/api/v1/deployments/${id}/_cfg`, () => HttpResponse.json(config)),
    http.get('http://localhost/api/v1/lookup', () => HttpResponse.json([])),
    http.get('http://localhost/api/v1/buildProjects', () => HttpResponse.json({ projects: [] })),
    http.get('http://localhost/api/v1/license/entitlements', () => HttpResponse.json({ capabilities: [] })),
    http.get('http://localhost/api/v1/images/:platform/nginx/_ports', () => HttpResponse.json({ ports: ['8080'] })),
    http.get('http://localhost/api/v1/platforms/:platform/security/workloads/Deployment/:id', () =>
      HttpResponse.json(null),
    ),
  );
  const open = () =>
    renderCitadelRoutes([{ path: '/deployments/edit/:id', element: <DeploymentForm mode="edit" /> }], {
      route: `/deployments/edit/${id}`,
      auth: { accessToken: `header.${btoa(JSON.stringify({ sub: 'port-test' }))}.signature` },
    });
  const first = open();
  const hostPort = await screen.findByRole('spinbutton', { name: 'Host port for 8080' });
  expect(hostPort).toHaveValue(8085);
  fireEvent.change(hostPort, { target: { value: '8086' } });
  first.unmount();
  const { queryClient } = open();
  await waitFor(() => expect(screen.getByPlaceholderText('Host port')).toHaveValue(8086));

  const configKey = ['getDeploymentConfig', { deploymentId: id }];
  const saved = { ...config, rowVersion: 12, filesPending: true, spec: { ...config.spec, ports: ['8086:8080'] } };
  let finishSave!: () => void;
  const response = new Promise<void>((resolve) => {
    finishSave = resolve;
  });
  const url = `http://localhost/api/v1/deployments/${id}`;
  server.use(
    http.get(`${url}/_cfg`, () => HttpResponse.json(saved)),
    http.patch(url, async () => {
      queryClient.setQueryData(configKey, { data: saved });
      await response;
      return HttpResponse.json(saved);
    }),
  );
  try {
    fireEvent.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    expect(await screen.findByText('Redeployment required')).toBeVisible();
    expect(screen.queryByText('Configuration changed')).not.toBeInTheDocument();
  } finally {
    finishSave();
  }
  await waitFor(() => expect(screen.queryByText('Discard draft')).not.toBeInTheDocument());
  expect(screen.getByPlaceholderText('Host port')).toHaveValue(8086);

  fireEvent.change(screen.getByPlaceholderText('Host port'), { target: { value: '8087' } });
  queryClient.setQueryData(configKey, { data: { ...config, rowVersion: 13 } });
  expect(await screen.findByText('Configuration changed')).toBeVisible();
  expect(screen.getByPlaceholderText('Host port')).toHaveValue(8087);
});

it('highlights the first Deploy even without an applied configuration to compare against', () => {
  const Actions = DeploymentFormComponents.EditForm!.Header.ActionButtons;
  const resource = {
    ...deployment(DeploymentStatus.Created),
    name: 'web',
    dockerContainerId: null,
    hasPendingDesiredChanges: false,
  };
  const { rerender } = renderCitadel(<Actions resource={resource} />);
  const deploy = () => screen.getByRole('button', { name: 'Deploy' });
  expect(deploy()).toHaveClass('motion-safe:animate-pending-action');
  rerender(<Actions resource={{ ...resource, needsSopsCredential: true }} />);
  expect(deploy()).toBeDisabled();
  expect(deploy()).not.toHaveClass('motion-safe:animate-pending-action');
  rerender(<Actions resource={{ ...resource, controlState: ResourceControlState.Processing }} />);
  expect(deploy()).toBeDisabled();
  expect(deploy()).not.toHaveClass('motion-safe:animate-pending-action');
  rerender(<Actions resource={{ ...resource, status: DeploymentStatus.Healthy, dockerContainerId: 'running' }} />);
  expect(screen.getByRole('button', { name: 'Redeploy' })).not.toHaveClass('motion-safe:animate-pending-action');
});

it.each([DeploymentStatus.Failed, DeploymentStatus.Degraded])(
  'shows the failed apply and highlights retry after a rename with no linked container (%s)',
  async (status) => {
    const Actions = DeploymentFormComponents.EditForm!.Header.ActionButtons;
    const resource = {
      ...deployment(status),
      name: 'nginx-01',
      dockerContainerId: null,
      hasPendingDesiredChanges: status === DeploymentStatus.Failed,
    };
    const { user, rerender } = renderCitadel(
      <>
        <SubHeader resource={resource} />
        <Actions resource={resource} />
      </>,
    );
    expect(screen.queryByText('Container missing')).not.toBeInTheDocument();
    expect(screen.getByText(message)).toBeVisible();
    const button = () => screen.getByRole('button', { name: 'Redeploy' });
    expect(button()).toHaveClass('motion-safe:animate-pending-action');
    await user.hover(button());
    expect(await screen.findByRole('tooltip')).toHaveTextContent('retry with the saved name and configuration');
    await user.unhover(button());
    const offline = { ...resource, platformStatus: PlatformStatus.Offline };
    rerender(
      <>
        <SubHeader resource={offline} />
        <Actions resource={offline} />
      </>,
    );
    expect(screen.getByText('Platform unavailable')).toBeVisible();
    expect(screen.getByText(message)).toBeVisible();
    expect(screen.queryByText('Container missing')).not.toBeInTheDocument();
    expect(button()).not.toHaveClass('motion-safe:animate-pending-action');
    rerender(
      <Actions
        resource={{
          ...resource,
          status: DeploymentStatus.Healthy,
          dockerContainerId: 'running',
          hasPendingDesiredChanges: false,
        }}
      />,
    );
    expect(button()).not.toHaveClass('motion-safe:animate-pending-action');
  },
);

it('offers Redeploy for a container left in Created after a failed start', () => {
  const Actions = DeploymentFormComponents.EditForm!.Header.ActionButtons;
  const resource = { ...deployment(DeploymentStatus.Created), name: 'web' };
  const { rerender } = renderCitadel(<Actions resource={{ ...resource, dockerContainerId: null }} />);
  expect(screen.getByRole('button', { name: 'Deploy' })).toBeEnabled();

  rerender(<Actions resource={resource} />);
  expect(screen.getByRole('button', { name: 'Redeploy' })).toBeEnabled();
});

it('highlights a saved correction when Docker created the container but rejected its first start', () => {
  const Actions = DeploymentFormComponents.EditForm!.Header.ActionButtons;
  const resource = { ...deployment(DeploymentStatus.Failed), name: 'web', hasPendingDesiredChanges: true };
  const { rerender } = renderCitadel(<Actions resource={resource} />);
  const button = () => screen.getByRole('button', { name: 'Redeploy' });
  expect(button()).toHaveClass('motion-safe:animate-pending-action');
  rerender(<Actions resource={{ ...resource, status: DeploymentStatus.Healthy, hasPendingDesiredChanges: false }} />);
  expect(button()).not.toHaveClass('motion-safe:animate-pending-action');
});

it('shows manual image updates with Auto Update disabled and hides stale versions on failure', () => {
  const resource = deployment(DeploymentStatus.Healthy);
  const autoUpdateState = {
    status: AutoUpdateStatus.UpdateAvailable,
    lastCheckedAt: failedApply.createdAt,
    imageDetails: [
      { os: 'linux', architecture: 'amd64', currentVersion: '1.8.4', availableVersion: '1.9.0', rebuilt: false },
    ],
  };
  const { rerender } = renderCitadel(<SubHeader resource={{ ...resource, autoUpdateState }} />);
  expect(screen.getByText('1.8.4 → 1.9.0')).toBeVisible();
  expect(screen.getByText('Redeploy')).toBeVisible();
  rerender(<SubHeader resource={{ ...resource, autoUpdateState, platformStatus: PlatformStatus.Offline }} />);
  expect(screen.getByText('1.8.4 → 1.9.0')).toBeVisible();
  expect(screen.queryByText('Redeploy')).toBeNull();
  rerender(
    <SubHeader resource={{ ...resource, autoUpdateState: { ...autoUpdateState, status: AutoUpdateStatus.Failed } }} />,
  );
  expect(screen.queryByText('1.8.4 → 1.9.0')).toBeNull();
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

  it.each(['DeploymentApplied', 'DeploymentPolicyEvaluated', 'DeploymentRuntimeFindingsChanged'] as const)(
    'shares the policy read and clears %s warnings when checks are disabled',
    async (type) => {
      let mode = 'Evaluate';
      const read = vi.fn(() => HttpResponse.json({ policy: { mode, protections: [] }, overrides: {} }));
      server.use(http.get('http://localhost/api/v1/platforms/p/security/workloads/Deployment/d', read));
      const message = 'Enable no-new-privileges.';
      const info: LatestActivityView['info'] =
        type === 'DeploymentApplied'
          ? { $type: type, result: { message } }
          : type === 'DeploymentPolicyEvaluated'
            ? { $type: type, findings: [message], revision: 1, operation_id: 'start', action: 'Start' }
            : { $type: type, findings: [message], revision: 1, truncated: false };
      const resource = {
        ...deployment(DeploymentStatus.Healthy, { ...failedApply, status: ActivityStatus.Warning, info }),
        platformId: 'p',
        id: 'd',
      };
      const { queryClient } = renderCitadel(
        <>
          <SubHeader resource={resource} />
          <WorkloadProtectionsIndicator platformId="p" kind="Deployment" resourceId="d" />
        </>,
      );
      const heading = /Last operation warning|Runtime security check/;
      expect(await screen.findByText(heading)).toBeVisible();
      expect(read).toHaveBeenCalledOnce();
      mode = 'Disabled';
      await queryClient.invalidateQueries({ queryKey: ['getWorkloadProtections', { id: 'p' }] });
      await waitFor(() => expect(screen.queryByText(heading)).not.toBeInTheDocument());
      expect(read).toHaveBeenCalledTimes(2);
    },
  );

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

it('shows binding changes across tabs and clears the reminder with the next applied snapshot', () => {
  const Actions = DeploymentFormComponents.EditForm!.Header.ActionButtons;
  const page = (bindingStatus?: string, needsSopsCredential = false) => {
    const resource = {
      ...deployment(DeploymentStatus.Healthy),
      name: 'web',
      latestActivityView: null,
      bindingStatus,
      needsSopsCredential,
      hasPendingDesiredChanges: !!bindingStatus,
    };
    return (
      <>
        <SubHeader resource={resource} />
        <Actions resource={resource} />
      </>
    );
  };
  const { rerender } = renderCitadel(page('Changed'));
  const button = () => screen.getByRole('button', { name: 'Redeploy' });
  expect(button()).toHaveClass('motion-safe:animate-pending-action');
  expect(screen.getByText('Redeployment required')).toBeVisible();
  expect(screen.getByText(/Referenced variables or secrets have changed/)).toBeVisible();
  rerender(page('Changed', true));
  expect(button()).toBeDisabled();
  expect(screen.getByText('SOPS credential required')).toBeVisible();
  expect(screen.queryByText('Redeployment required')).toBeNull();
  rerender(page('Missing', true));
  expect(screen.getByText('Review bindings')).toBeVisible();
  rerender(page('Missing'));
  expect(screen.getByText('Review bindings')).toBeVisible();
  expect(button()).not.toHaveClass('motion-safe:animate-pending-action');
  expect(screen.queryByText('Redeployment required')).not.toBeInTheDocument();
  rerender(page());
  expect(screen.queryByText('Review bindings')).not.toBeInTheDocument();
  expect(button()).not.toHaveClass('motion-safe:animate-pending-action');
});

it('stages encrypted dotenv replacements separately and never drafts or reuses the saved binding', async () => {
  mockLocalDeployment();
  const patch = vi.fn();
  const config = {
    id: 'web',
    name: 'web',
    platformId: 'host',
    rowVersion: 4,
    spec: {
      image: { $type: 'Local', imageId: 'nginx' },
      networks: ['bridge'],
      environmentVariables: ['PORT=8080'],
      sops: { path: 'old.env', revision: 'r1', credentialId: 'age', materialRevision: 7 },
    },
  };
  const preview = vi.fn();
  server.use(
    http.get('*/api/v1/deployments/web/sops/r1', () => {
      preview();
      return HttpResponse.json({ revision: 'r1', content: 'MODE=ENC[AES256_GCM,saved-ciphertext]' });
    }),
    http.get('*/api/v1/profile', () => HttpResponse.json({ id: 'person', authentication: { isSharedAccount: false } })),
    http.get('*/api/v1/deployments/web/_cfg', () => HttpResponse.json(config)),
    http.patch('*/api/v1/deployments/web', async ({ request }) => {
      patch(await request.json());
      return HttpResponse.json(config);
    }),
  );
  const { user, queryClient } = renderCitadelRoutes(
    [{ path: '/deployments/edit/:id', element: <DeploymentForm mode="edit" canViewResourceBindings /> }],
    {
      route: '/deployments/edit/web',
      auth: { accessToken: `header.${btoa(JSON.stringify({ sub: 'sops-test' }))}.signature` },
    },
  );
  const tab = await screen.findByRole('button', { name: 'old.env' });
  expect(preview).not.toHaveBeenCalled();
  await user.click(tab);
  await waitFor(() => expect(preview).toHaveBeenCalledOnce());
  expect(screen.getByText('Connected. All keys are added at deployment.')).toBeVisible();
  expect(await screen.findByRole('button', { name: 'Remove encrypted file' })).toBeVisible();
  const content = 'MODE=ENC[AES256_GCM,data:mock-ciphertext]\nsops_version=3.10';
  const file = new File([content], 'demo.enc.env');
  Object.defineProperty(file, 'arrayBuffer', { value: async () => new TextEncoder().encode(content).buffer });
  await user.upload(screen.getByLabelText('Upload encrypted replacement'), file);
  expect(await screen.findByRole('button', { name: 'demo.enc.env', pressed: true })).toBeVisible();
  expect(screen.getByText(/Read-only preview/)).toBeVisible();
  expect(JSON.stringify(localStorage)).not.toMatch(/saved-ciphertext|mock-ciphertext|demo.enc.env/);
  await user.click(screen.getByRole('button', { name: 'Environment' }));
  expect(document.body).not.toHaveTextContent('mock-ciphertext');
  fireEvent.click(screen.getAllByRole('button', { name: 'Save' })[0]);
  await waitFor(() => expect(patch).toHaveBeenCalledOnce());
  expect(patch.mock.calls[0][0].spec.sops).toEqual({ path: file.name, content });
  expect(patch.mock.calls[0][0].spec.environmentVariables).toEqual(['PORT=8080']);
  expect(
    queryClient
      .getMutationCache()
      .getAll()
      .map((entry) => entry.state.variables),
  ).toEqual([]);
});

it.each([true, false])('uses global Deployment binding access on create (%s)', async (allowed) => {
  mockLocalDeployment();
  server.use(
    http.get('*/api/v1/profile', () =>
      HttpResponse.json({
        id: 'person',
        authentication: { isSharedAccount: false },
        authorization: { canCreateDeploymentBindings: allowed },
      }),
    ),
  );
  const { user, queryClient } = renderCitadel(<DeploymentForm mode="add" />, { route: '/deployments/add' });
  await waitFor(() => expect(queryClient.getQueryData(['getCurrentProfile', {}])).toBeDefined());
  const file = new File([], 'demo.enc.env');
  Object.defineProperty(file, 'arrayBuffer', {
    value: async () => new TextEncoder().encode('sops_version=3.10').buffer,
  });
  await user.upload(screen.getByLabelText('Upload environment file'), file);
  if (!allowed) {
    expect(await screen.findByText(/can’t load SOPS files/)).toBeVisible();
    expect(screen.queryByText(file.name)).toBeNull();
    return;
  }
  expect(await screen.findByRole('button', { name: file.name, pressed: true })).toBeVisible();
  expect(screen.getByText('SOPS')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Remove encrypted file' }));
  expect(screen.queryByText(file.name)).toBeNull();
});
