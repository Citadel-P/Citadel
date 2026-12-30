import { prepareSwarmServiceSpecForWrite } from '@/lib/use-workload-draft';
import { createManagedSwarmService } from '@/test/factories/resources';
import {
  ManagedSwarmServiceView,
  PlatformType,
  PortPublishMode,
  SchedulingMode,
  SwarmServiceResources,
  SwarmNetworkView,
  SwarmServiceSpec,
  UpdateBehavior,
  WebhookAuthScheme,
  WebhookProvider,
} from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { act, fireEvent, screen, within } from '@testing-library/react';
import { Route, Routes } from 'react-router';
import {
  getServiceNetworkOptions,
  getSwarmResourceProfile,
  getSwarmResourcesForProfile,
  SwarmServiceForm,
} from './form';

const mutate = vi.hoisted(() => vi.fn());
const savePrivate = vi.hoisted(() => vi.fn());
const profile = vi.hoisted(() => vi.fn());
const platformId = '00000000-0000-0000-0000-000000000200';

vi.mock('@/lib/hooks', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/lib/hooks')>();
  return {
    ...actual,
    useMutate: () => ({ mutateAsync: mutate, savePrivate }),
    useRead: (resource: string) => {
      if (resource === 'getCurrentProfile') {
        return {
          data: { data: { id: 'alice', authentication: { isSharedAccount: false }, authorization: profile() } },
        };
      }
      if (resource === 'listPlatforms') {
        return {
          data: {
            data: {
              platforms: [
                { id: platformId, name: 'Production Swarm', type: PlatformType.DockerSwarm, status: 'Online' },
                { id: 'standalone', name: 'Standalone', type: PlatformType.Docker, status: 'Online' },
              ],
            },
          },
          isLoading: false,
        };
      }

      if (resource === 'listRegistries') {
        return {
          data: { data: { registries: [{ id: 'registry-1', name: 'Docker Hub', registryHost: 'docker.io' }] } },
          isLoading: false,
        };
      }

      if (resource === 'listBuildProjects') {
        return { data: { data: { projects: [] } }, isLoading: false };
      }

      if (resource === 'getSwarmServiceDuplicateDraft') {
        return {
          data: {
            data: {
              draft: {
                name: 'redis-service-copy',
                platformId,
                description: 'Copied service',
                spec: {
                  image: { $type: 'External', registryId: 'registry-1', imageTag: 'redis' },
                  schedulingMode: 'Replicated',
                  replicas: 1,
                },
                tagIds: [],
                duplicateSource: {
                  resourceType: 'SwarmService',
                  resourceId: 'source-service-id',
                  resourceName: 'redis-service',
                },
              },
              warnings: ['Published ports were removed from the duplicate.'],
            },
          },
          isFetching: false,
        };
      }

      if (resource === 'getSwarmServiceAdoptionDraft') {
        return {
          data: {
            data: {
              source: {
                dockerServiceId: 'service-1',
                name: 'external-web',
                platformId,
                platformName: 'Production Swarm',
              },
              draft: {
                name: 'external-web',
                platformId,
                description: 'Adopted from Docker Swarm Service external-web.',
                spec: {
                  image: {
                    $type: 'External',
                    registryId: '00000000-0000-0000-0000-000000000000',
                    imageTag: 'redis@sha256:344e3945a0b431c8ff1eecd58c5573538126bd756f02fc7e218ddf1fc2546366',
                  },
                  updateBehavior: 'Disabled',
                  schedulingMode: 'Replicated',
                  replicas: 2,
                  command: [],
                  arguments: [],
                  environment: [],
                  labels: { team: 'platform' },
                  ports: [],
                  networkIds: [],
                  mounts: [],
                  secrets: [],
                  configs: [],
                  placementConstraints: [],
                },
                tagIds: [],
              },
              issues: [],
              previewFingerprint: 'a'.repeat(64),
            },
          },
          isFetching: false,
        };
      }

      if (resource === 'lookup') {
        return { data: { data: [{ id: 'binding-1', name: 'LOG_LEVEL' }] }, isLoading: false };
      }

      return { data: { data: { items: [] } }, isLoading: false };
    },
  };
});

vi.mock('@/features/license/use-license-entitlements', () => ({
  useLicenseEntitlements: () => ({ hasCapability: () => true }),
}));

vi.mock('@/features/tags/components', () => ({
  ResourceTagSelector: () => <div>Tag selector</div>,
}));

vi.mock('@/lib/monaco', () => ({
  MonacoToArrayEditor: ({
    helperText,
    completionMode,
    validateItem,
  }: {
    helperText?: string;
    completionMode?: string;
    validateItem?: (value: string) => string | null;
  }) => (
    <div>
      <textarea aria-label={helperText ?? 'Editor'} />
      {completionMode === 'environment' && (
        <span data-testid="environment-diagnostic">{validateItem?.('LOG_LEVEL=${LOG_LEVELs}')}</span>
      )}
    </div>
  ),
  MonacoToDictionaryEditor: ({ helperText, value }: { helperText?: string; value?: Record<string, string> }) => (
    <textarea aria-label={helperText ?? 'Dictionary editor'} value={JSON.stringify(value ?? {})} readOnly />
  ),
  MonacoEditor: () => null,
  MonacoDiff: () => null,
}));

describe('SwarmServiceForm', () => {
  it('writes the polymorphic image discriminator before image properties', () => {
    const image = { registryId: 'registry-1', imageTag: 'redis', $type: 'External' } as const;
    const spec = { image } as SwarmServiceSpec;

    const result = prepareSwarmServiceSpecForWrite(spec);

    expect(Object.keys(result.image)[0]).toBe('$type');
    expect(result.image).toEqual(image);
    expect(JSON.stringify(result)).toContain('"image":{"$type":"External"');
  });

  it('restores a missing image discriminator from the selected image shape', () => {
    const spec = {
      image: { registryId: 'registry-1', imageTag: 'redis' },
    } as unknown as SwarmServiceSpec;

    expect(prepareSwarmServiceSpecForWrite(spec).image.$type).toBe('External');
  });

  it('excludes ingress from new selections but keeps an existing selection removable', () => {
    const networks = [
      { id: 'overlay', name: 'application', scope: 'Swarm', isIngress: false },
      { id: 'ingress', name: 'ingress', scope: 'Swarm', isIngress: true },
      { id: 'bridge', name: 'bridge', scope: 'Local', isIngress: false },
    ] as SwarmNetworkView[];

    expect(getServiceNetworkOptions(networks).map((network) => network.id)).toEqual(['overlay']);
    expect(getServiceNetworkOptions(networks, ['ingress']).map((network) => network.id)).toEqual([
      'overlay',
      'ingress',
    ]);
  });

  it('maps shared resource profiles to Swarm limits without inventing reservations', () => {
    const resources = getSwarmResourcesForProfile('xsmall');

    expect(resources).toEqual({
      limitNanoCpus: 250_000_000,
      limitMemoryBytes: 268_435_456,
      reservationNanoCpus: null,
      reservationMemoryBytes: null,
    });
    expect(getSwarmResourceProfile(resources)).toBe('xsmall');
    expect(getSwarmResourcesForProfile('automatic')).toBeNull();
  });

  it('shows Custom when existing values do not match a preset', () => {
    const resources: SwarmServiceResources = {
      limitNanoCpus: 750_000_000,
      limitMemoryBytes: 768 * 1024 * 1024,
      reservationNanoCpus: 250_000_000,
    };

    expect(getSwarmResourceProfile(resources)).toBe('custom');
  });

  it('uses the standard Citadel form sections and the platform from the route', () => {
    renderCitadel(
      <Routes>
        <Route path="/platforms/:platformId/services/add" element={<SwarmServiceForm mode="add" />} />
      </Routes>,
      { route: `/platforms/${platformId}/services/add` },
    );

    expect(screen.getByRole('textbox', { name: 'Name' })).toBeVisible();
    expect(screen.getByRole('textbox', { name: 'Description' })).toBeVisible();
    expect(screen.getByRole('combobox', { name: 'Platform' })).toHaveTextContent('Production Swarm');
    expect(screen.getByRole('heading', { name: 'Scheduling' })).toBeVisible();
    expect(screen.getAllByText('Image').length).toBeGreaterThan(0);
    expect(screen.getAllByText('Networks').length).toBeGreaterThan(0);
    expect(screen.getAllByText('Storage').length).toBeGreaterThan(0);
    expect(screen.getAllByText('Advanced').length).toBeGreaterThan(0);
    expect(screen.getAllByText('Resources and Placement').length).toBeGreaterThan(0);
    const resourceProfile = screen.getByRole('combobox', { name: 'Resources' });
    expect(resourceProfile).toHaveTextContent('Automatic');
    expect(screen.queryByRole('spinbutton', { name: 'CPU Reservation' })).not.toBeInTheDocument();
    expect(screen.getAllByText('Health Check').length).toBeGreaterThan(0);
    expect(screen.getAllByText('Rolling Update').length).toBeGreaterThan(0);
    expect(screen.getByRole('textbox', { name: '# KEY=value' })).toBeVisible();
    const form = screen.getByRole('main');
    const advancedHeading = within(form).getByText('Advanced');
    const webhookHeading = within(form).getByRole('heading', { name: 'Webhook' });
    expect(advancedHeading.compareDocumentPosition(webhookHeading)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    const navigation = screen.getByRole('navigation', { name: 'Form sections' });
    const sections = within(navigation)
      .getAllByRole('link')
      .map((link) => link.textContent);
    expect(sections.slice(0, 9)).toEqual([
      'Platform',
      'Details',
      'Scheduling',
      'Image',
      'Networks',
      'Storage',
      'Environment',
      'Configuration Files',
      'Auto Update',
    ]);
    expect(sections.at(-1)).toBe('Labels');
    expect(within(navigation).queryByRole('link', { name: 'Mounts' })).not.toBeInTheDocument();
    expect(within(navigation).queryByRole('link', { name: 'Placement Constraints' })).not.toBeInTheDocument();
    expect(screen.getByTestId('environment-diagnostic')).toHaveTextContent(
      'LOG_LEVELs is missing from Service and global Bindings.',
    );
  }, 10_000);

  it('keeps policy headings and switches accessible when their settings expand', async () => {
    const { user } = renderCitadel(<SwarmServiceForm mode="add" />);
    for (const [name, field] of [
      ['Health Check', 'Interval'],
      ['Rolling Update', 'Parallelism'],
    ]) {
      const toggle = screen.getByRole('switch', { name });
      const heading = screen.getByRole('heading', { name });
      expect(toggle).not.toBeChecked();
      await user.click(toggle);
      expect(screen.getByRole('switch', { name })).toBeChecked();
      expect(screen.getByRole('heading', { name })).toBe(heading);
      expect(screen.getByRole('spinbutton', { name: field })).toBeVisible();
      await user.click(toggle);
      expect(screen.queryByRole('spinbutton', { name: field })).not.toBeInTheDocument();
    }
  });

  it.each([
    [null, SchedulingMode.Replicated, true, true],
    ['deployed', SchedulingMode.Replicated, false, true],
    ['deployed', SchedulingMode.Global, false, false],
  ] as const)(
    'shows only editable scheduling controls for %s / %s',
    (dockerServiceId, schedulingMode, canSelectMode, canScale) => {
      const resource = createManagedSwarmService({ platformId, dockerServiceId });
      resource.spec = { ...resource.spec, schedulingMode, replicas: canScale ? 2 : null };
      renderCitadel(<SwarmServiceForm mode="edit" resource={resource} />);
      expect(screen.queryByRole('heading', { name: 'Platform' })).not.toBeInTheDocument();
      expect(screen.queryByRole('combobox', { name: 'Platform' })).not.toBeInTheDocument();
      expect(!!screen.queryByRole('radiogroup', { name: 'Mode' })).toBe(canSelectMode);
      expect(!!screen.queryByRole('spinbutton', { name: 'Replicas' })).toBe(canScale);
      expect(!!screen.queryByRole('link', { name: 'Scheduling' })).toBe(canSelectMode || canScale);
      expect(screen.getByRole('radiogroup', { name: 'Image Source' })).toBeVisible();
    },
  );

  it('returns to a clean form after removing a newly added configuration file', async () => {
    const resource = {
      ...createManagedSwarmService(),
      id: 'service-id',
      platformId,
      rowVersion: 1,
      tags: [],
      spec: { image: { $type: 'External', registryId: 'registry-1', imageTag: 'redis' } },
    } as ManagedSwarmServiceView;
    const { user } = renderCitadel(
      <Routes>
        <Route path="/services/edit/:id" element={<SwarmServiceForm mode="edit" resource={resource} />} />
      </Routes>,
      { route: '/services/edit/service-id' },
    );
    const button = (name: string) => screen.getByRole('button', { name });
    expect(button('Preview Changes')).toBeDisabled();
    await user.click(button('Add configuration file'));
    await user.type(screen.getByLabelText('Filename'), 'app.json');
    await user.click(button('Create file'));
    expect(screen.getAllByRole('button', { name: 'Preview Changes' })[0]).toBeEnabled();
    await user.click(button('File actions'));
    await user.click(screen.getByRole('menuitem', { name: 'Remove file' }));
    expect(button('Preview Changes')).toBeDisabled();
  });

  it('saves durations in nanoseconds without changing neighboring policy settings', async () => {
    const resource = createManagedSwarmService({ id: 'service-id', platformId, rowVersion: 1 });
    resource.spec = {
      ...resource.spec,
      schedulingMode: SchedulingMode.Replicated,
      replicas: 1,
      healthCheck: { test: ['CMD', 'true'], retries: 3, intervalNanoseconds: 5_000_000_000 },
      restartPolicy: { maximumAttempts: 4, delayNanoseconds: 2_000_000_000 },
      updatePolicy: { parallelism: 2 },
      sops: { path: 'old.env', revision: 'r1', credentialId: 'age', materialRevision: 7 },
    };
    const { user } = renderCitadel(
      <Routes>
        <Route path="/services/edit/:id" element={<SwarmServiceForm mode="edit" resource={resource} />} />
      </Routes>,
      { route: '/services/edit/service-id' },
    );
    const duration = (name: string) => screen.getByRole('spinbutton', { name });
    expect(duration('Interval')).toHaveValue(5);
    fireEvent.change(duration('Interval'), { target: { value: '10' } });
    fireEvent.change(duration('Restart Delay'), { target: { value: '' } });
    fireEvent.change(duration('Delay'), { target: { value: '3' } });
    fireEvent.change(duration('Stop Grace Period'), { target: { value: '0' } });
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    expect(mutate).toHaveBeenCalledOnce();
    expect(mutate.mock.calls[0][0].data.spec.sops).toBeUndefined();
    expect(mutate.mock.calls[0][0].data.spec).toMatchObject({
      healthCheck: { test: ['CMD', 'true'], retries: 3, intervalNanoseconds: 10_000_000_000 },
      restartPolicy: { maximumAttempts: 4, delayNanoseconds: null },
      updatePolicy: { parallelism: 2, delayNanoseconds: 3_000_000_000 },
      stopGracePeriodNanoseconds: 0,
    });
  });

  it.each([true, false])('uses Swarm Service binding access when creating with SOPS (%s)', async (allowed) => {
    profile.mockReturnValue({ canCreateSwarmServiceBindings: allowed, canCreateDeploymentBindings: !allowed });
    const { user } = renderCitadel(<SwarmServiceForm mode="add" />);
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
    await user.click(screen.getByRole('button', { name: 'Remove encrypted file' }));
    expect(screen.queryByText(file.name)).toBeNull();
  });

  it('saves encrypted uploads privately without drafting the file or replacing ordinary variables', async () => {
    const resource = createManagedSwarmService({
      id: 'service-id',
      platformId,
      rowVersion: 4,
      capabilities: { canWrite: true, canViewResourceBindings: true } as ManagedSwarmServiceView['capabilities'],
    });
    resource.spec = {
      ...resource.spec,
      schedulingMode: SchedulingMode.Replicated,
      replicas: 1,
      environment: ['PORT=8080'],
    };
    const { user } = renderCitadel(
      <Routes>
        <Route path="/services/edit/:id" element={<SwarmServiceForm mode="edit" resource={resource} />} />
      </Routes>,
      {
        route: '/services/edit/service-id',
        auth: { accessToken: `header.${btoa(JSON.stringify({ sub: 'alice' }))}.signature` },
      },
    );
    const content = 'MODE=ENC[AES256_GCM,data:mock-ciphertext]\nsops_version=3.10';
    const file = new File([content], 'demo.enc.env');
    Object.defineProperty(file, 'arrayBuffer', { value: async () => new TextEncoder().encode(content).buffer });
    await user.upload(screen.getByLabelText('Upload environment file'), file);
    expect(await screen.findByRole('button', { name: file.name, pressed: true })).toBeVisible();
    expect(JSON.stringify(localStorage)).not.toMatch(/mock-ciphertext|demo.enc.env/);
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    expect(mutate).not.toHaveBeenCalled();
    expect(savePrivate).toHaveBeenCalledExactlyOnceWith({
      id: 'service-id',
      data: { rowVersion: 4, spec: { ...resource.spec, sops: { path: file.name, content } } },
    });
  });

  it('saves a loaded environment with missing references without requesting binding creation', async () => {
    const resource = createManagedSwarmService({ id: 'service-id', platformId, rowVersion: 1 });
    resource.spec = { ...resource.spec, schedulingMode: SchedulingMode.Replicated, replicas: 1 };
    const { user } = renderCitadel(
      <Routes>
        <Route path="/services/edit/:id" element={<SwarmServiceForm mode="edit" resource={resource} />} />
      </Routes>,
      { route: '/services/edit/service-id' },
    );
    const lines = ['# example', 'APP_NAME=Citadel', '', 'TOKEN=${UNKNOWN}', ''];
    const file = new File([lines.join('\n')], '.env');
    Object.defineProperty(file, 'arrayBuffer', {
      value: async () => new TextEncoder().encode(lines.join('\n')).buffer,
    });
    await user.upload(screen.getByLabelText('Upload environment file'), file);
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    expect(mutate).toHaveBeenCalledOnce();
    const { spec } = mutate.mock.calls[0][0].data;
    expect(spec.environment).toEqual(lines);
    expect(spec).not.toHaveProperty('environmentImport');
  });

  it('keeps a published port edit through a live save and flags subsequent conflicts', async () => {
    const resource = createManagedSwarmService({ id: 'service-id', platformId });
    const view = (rowVersion: number, publishedPort: number) => {
      const ports = [{ targetPort: 80, publishedPort, protocol: 'tcp', publishMode: PortPublishMode.Ingress }];
      const spec = { ...resource.spec, schedulingMode: SchedulingMode.Replicated, replicas: 1, ports };
      return (
        <Routes>
          <Route
            path="/services/edit/:id"
            element={<SwarmServiceForm mode="edit" resource={{ ...resource, spec, rowVersion }} />}
          />
        </Routes>
      );
    };
    const { user, rerender } = renderCitadel(view(1, 8085), { route: '/services/edit/service-id' });
    let finish!: () => void;
    mutate.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    );
    const port = () => screen.getByLabelText('Published port 1');
    fireEvent.change(port(), { target: { value: '8086' } });
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    expect(mutate).toHaveBeenCalledOnce();
    rerender(view(2, 8086));
    expect(screen.queryByText('Configuration changed')).not.toBeInTheDocument();
    await act(async () => finish());
    fireEvent.change(port(), { target: { value: '8087' } });
    rerender(view(3, 8088));
    expect(screen.getByText('Configuration changed')).toBeVisible();
    expect(port()).toHaveValue(8087);
    expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled();
  });

  it('hydrates an external registry and image reference when editing', () => {
    const resource = {
      ...createManagedSwarmService(),
      id: 'service-id',
      name: 'redis-service',
      platformId,
      rowVersion: 1,
      tags: [],
      spec: {
        image: {
          $type: 'External',
          registryId: 'registry-1',
          imageTag: 'redis',
        },
      },
    } as ManagedSwarmServiceView;

    renderCitadel(
      <Routes>
        <Route
          path="/platforms/:platformId/services/edit/:id"
          element={<SwarmServiceForm mode="edit" resource={resource} />}
        />
      </Routes>,
      { route: `/platforms/${platformId}/services/edit/${resource.id}` },
    );

    expect(screen.getByRole('combobox', { name: 'Container Registry' })).toHaveTextContent('Docker Hub');
    expect(screen.getByRole('textbox', { name: 'Image Reference' })).toHaveValue('redis');
  });

  it('disables an enabled webhook when image update behavior is disabled', async () => {
    const resource = {
      ...createManagedSwarmService(),
      id: 'service-id',
      name: 'redis-service',
      platformId,
      rowVersion: 1,
      tags: [],
      spec: {
        image: {
          $type: 'External',
          registryId: 'registry-1',
          imageTag: 'redis',
        },
        updateBehavior: UpdateBehavior.Notify,
        webhook: {
          enabled: true,
          provider: WebhookProvider.Generic,
          authScheme: WebhookAuthScheme.BearerToken,
          hasSecret: true,
        },
      },
    } as ManagedSwarmServiceView;

    const { user } = renderCitadel(
      <Routes>
        <Route
          path="/platforms/:platformId/services/edit/:id"
          element={<SwarmServiceForm mode="edit" resource={resource} />}
        />
      </Routes>,
      { route: `/platforms/${platformId}/services/edit/${resource.id}` },
    );

    expect(screen.getByText('Generic / CI')).toBeVisible();
    await user.click(screen.getByRole('combobox', { name: 'Auto Update' }));
    await user.keyboard('{Home}{Enter}');

    expect(screen.queryByText('Generic / CI')).not.toBeInTheDocument();
    const webhookSwitch = document.getElementById('swarm-service-update-webhook-enabled');
    expect(webhookSwitch).not.toBeNull();
    expect(webhookSwitch).not.toBeChecked();
  });

  it('loads a duplicate draft into the add form', async () => {
    renderCitadel(
      <Routes>
        <Route path="/platforms/:platformId/services/add" element={<SwarmServiceForm mode="add" />} />
      </Routes>,
      { route: `/platforms/${platformId}/services/add?duplicateFrom=source-service-id` },
    );

    expect(await screen.findByRole('textbox', { name: 'Name' })).toHaveValue('redis-service-copy');
    expect(screen.getByRole('textbox', { name: 'Description' })).toHaveValue('Copied service');
    expect(screen.getByRole('combobox', { name: 'Container Registry' })).toHaveTextContent('Docker Hub');
    expect(screen.getByRole('textbox', { name: 'Image Reference' })).toHaveValue('redis');
    expect(screen.getByText(/No Service has been created yet/)).toBeVisible();
    expect(screen.getByText('Published ports were removed from the duplicate.')).toBeVisible();
  });

  it('loads an unmanaged Service adoption draft for review', async () => {
    const { user } = renderCitadel(
      <Routes>
        <Route path="/platforms/:platformId/services/add" element={<SwarmServiceForm mode="add" />} />
      </Routes>,
      { route: `/platforms/${platformId}/services/add?adoptFrom=service-1` },
    );

    expect(await screen.findByRole('textbox', { name: 'Name' })).toHaveValue('external-web');
    expect(screen.getByRole('textbox', { name: 'Description' })).toHaveValue(
      'Adopted from Docker Swarm Service external-web.',
    );
    const imageReference = screen.getByRole('textbox', { name: 'Image Reference' });
    const autoUpdate = screen.getByRole('combobox', { name: 'Auto Update' });
    expect(imageReference).toHaveValue('redis@sha256:344e3945a0b431c8ff1eecd58c5573538126bd756f02fc7e218ddf1fc2546366');
    expect(autoUpdate).toBeDisabled();
    expect(screen.getByText('Auto update is unavailable for an image pinned by digest.')).toBeVisible();
    expect(screen.getByRole('combobox', { name: 'Platform' })).toBeDisabled();
    const imageSource = screen.getByRole('radiogroup', { name: 'Image Source' });
    expect(within(imageSource).getByRole('radio', { name: 'External' })).toBeDisabled();
    expect(within(imageSource).getByRole('radio', { name: 'Build' })).toBeDisabled();
    expect(screen.getByRole('textbox', { name: '# KEY=value' })).toHaveValue('{"team":"platform"}');
    const adoptButtons = screen.getAllByRole('button', { name: 'Adopt Service' });
    expect(adoptButtons).not.toHaveLength(0);
    expect(adoptButtons.every((button) => button.hasAttribute('disabled'))).toBe(true);

    expect(screen.queryByRole('button', { name: 'Track tag' })).not.toBeInTheDocument();
    await user.clear(imageReference);
    await user.paste('redis:7@sha256:' + 'a'.repeat(64));
    expect(autoUpdate).toBeDisabled();
    await user.click(screen.getByRole('button', { name: 'Track tag' }));
    expect(imageReference).toHaveValue('redis:7');

    await user.clear(imageReference);
    await user.type(imageReference, 'redis');

    expect(autoUpdate).toBeEnabled();
    expect(screen.queryByText('Auto update is unavailable for an image pinned by digest.')).not.toBeInTheDocument();
    await user.click(autoUpdate);
    expect(screen.getByRole('option', { name: /Auto deploy/ })).toHaveAttribute('aria-disabled', 'true');
    await user.click(screen.getByText('Notify only'));
    expect(autoUpdate).toHaveTextContent('Notify only');

    await user.click(screen.getByRole('combobox', { name: 'Container Registry' }));
    await user.click(screen.getByText('Docker Hub'));

    expect(
      screen.getAllByRole('button', { name: 'Adopt Service' }).every((button) => !button.hasAttribute('disabled')),
    ).toBe(true);
  }, 10_000);
});
