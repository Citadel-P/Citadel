import { CitadelIcons } from '@/lib/icons';
import { Braces, CalendarClock, Files, PackagePlus } from 'lucide-react';
import { advancedSection, validateNonNegativeRequired } from './advanced';
export { getSwarmResourceProfile, getSwarmResourcesForProfile } from './advanced';
import { resourceDetails } from '@/components/custom/resource-details';
import { useQueryClient } from '@tanstack/react-query';
import { invalidateCredentials } from '@/features/credentials/queries';
import { useUploadedEnvironmentActor } from '@/features/bindings/uploaded-environment';
import { ManagedFiles } from '@/components/custom/workload-files';
import { useWorkloadReconciliation } from '@/hooks/useWorkloadReconciliation';
import { WorkloadEnvironment } from '@/components/custom/workload-environment';
import {
  normalizeWorkloadUpdate,
  previewWorkload,
  useWorkloadDraft,
  withoutSops,
  prepareSwarmServiceSpecForWrite,
} from '@/lib/use-workload-draft';
import { useConfigurationCopyReview } from '@/components/custom/use-configuration-copy-review';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useParams, useSearchParams } from 'react-router';
import {
  AdoptSwarmServiceInput,
  CreateSwarmServiceInput,
  LicenseCapability,
  LookupResourceType,
  ManagedSwarmServiceView,
  PlatformType,
  SwarmServiceConfigReference,
  SchedulingMode,
  SwarmServiceSecretReference,
  SwarmServiceSpec,
  SwarmServiceImageInfo,
  SwarmNetworkView,
  UpdateBehavior,
} from '@/api/generated/api.types';
import {
  FieldNumber,
  defineField,
  defineGroupField,
  defineRowField,
  defineSection,
  FieldInput,
  FormShell,
  ItemSelector,
} from '@/components/custom/form-builder';
import { MultiResourceSelectorField, ResourceSelectorField } from '@/components/custom/common';
import { AlertMessage } from '@/components/custom/alert-message';
import { useMutate, useRead, useSaveResource } from '@/lib/hooks';
import { ServiceMountsField, ServicePortsField, ServiceReferencesField } from './service-fields';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { Button } from '@/components/ui/button';

export type FormValue = CreateSwarmServiceInput & { rowVersion?: number };

const EMPTY_RESOURCE_BINDING_LOOKUP: { name: string }[] = [];
const imageSources = {
  External: { label: 'External', description: 'Pull a tagged image from a container registry.' },
  Build: { label: 'Build', description: 'Use the latest successful output from a Build Project.' },
};

const schedulingModes = {
  Replicated: { label: 'Replicated', description: 'Run a fixed number of replicas.' },
  Global: { label: 'Global', description: 'Run one task on every eligible node.' },
};

function schedulingFields(mode: SchedulingMode | undefined, locked: boolean) {
  const items = [];
  if (!locked)
    items.push(
      defineField<FormValue, 'spec.schedulingMode'>({
        key: 'spec.schedulingMode',
        label: 'Mode',
        required: true,
        render: (value, set) => (
          <ItemSelector
            value={value}
            segmented
            collection={schedulingModes}
            onChange={(schedulingMode: SchedulingMode) =>
              set((previous) => ({
                spec: {
                  ...previous.spec!,
                  schedulingMode,
                  replicas: schedulingMode === SchedulingMode.Global ? null : (previous.spec?.replicas ?? 1),
                },
              }))
            }
          />
        ),
      }),
    );
  if (mode === SchedulingMode.Replicated)
    items.push(
      defineField<FormValue, 'spec.replicas'>({
        key: 'spec.replicas',
        label: 'Replicas',
        required: true,
        validate: validateNonNegativeRequired('Replicas'),
        render: (value, set) => (
          <FieldNumber
            stepper
            max={2147483647}
            min={0}
            value={value ?? ''}
            onChange={(replicas) => set((previous) => ({ spec: { ...previous.spec!, replicas: replicas ?? null } }))}
          />
        ),
      }),
    );
  return items.length
    ? [
        defineGroupField<FormValue>({
          id: 'scheduling',
          navigation: { icon: CalendarClock },
          label: 'Scheduling',
          items,
        }),
      ]
    : [];
}

const updateBehaviors = {
  Disabled: {
    label: 'Disabled',
    description: 'Do not check for updates automatically. Manual checks remain available.',
  },
  Notify: { label: 'Notify only', description: 'Report when the image changes for this tag.' },
  AutoDeploy: { label: 'Auto deploy', description: 'Apply an available image update automatically.' },
};

function updateSettings(updateBehavior: UpdateBehavior, webhook: SwarmServiceSpec['webhook']) {
  return {
    updateBehavior,
    ...(updateBehavior === UpdateBehavior.Disabled && webhook?.enabled && { webhook: { ...webhook, enabled: false } }),
  };
}

const defaultSpec = (): SwarmServiceSpec => ({
  image: { $type: 'External', registryId: '', imageTag: '' },
  updateBehavior: UpdateBehavior.Disabled,
  schedulingMode: SchedulingMode.Replicated,
  replicas: 1,
  command: [],
  arguments: [],
  environment: [],
  labels: {},
  ports: [],
  networkIds: [],
  mounts: [],
  secrets: [],
  configs: [],
  placementConstraints: [],
});

export const getServiceNetworkOptions = (
  networks: SwarmNetworkView[],
  selectedIds: string[] = [],
): SwarmNetworkView[] =>
  networks.filter(
    (network) => network.scope.toLowerCase() === 'swarm' && (!network.isIngress || selectedIds.includes(network.id)),
  );

export const SwarmServiceForm = ({
  mode,
  resource,
  disabled,
}: {
  mode: 'add' | 'edit';
  resource?: ManagedSwarmServiceView;
  disabled?: boolean;
}) => {
  const { id, platformId } = useParams();
  const [searchParams] = useSearchParams();
  const duplicateFrom = mode === 'add' ? searchParams.get('duplicateFrom') : null;
  const adoptFrom = mode === 'add' ? searchParams.get('adoptFrom') : null;
  const requestedPlatformId = platformId ?? searchParams.get('platformId') ?? '';
  const duplicateDraftLoadedRef = useRef<string | null>(null);
  const adoptionDraftLoadedRef = useRef<string | null>(null);
  const adoptionConfirmationResolver = useRef<((confirmed: boolean) => void) | null>(null);
  const [adoptionConfirmationOpen, setAdoptionConfirmationOpen] = useState(false);
  const queryClient = useQueryClient();
  const create = useMutate('createSwarmService');
  const adopt = useMutate('adoptSwarmService');
  const updateService = useMutate('updateSwarmService');
  const reconcile = useWorkloadReconciliation('SwarmService', id);
  const [update, setUpdate] = useState<Partial<FormValue>>({});
  const platformsQuery = useRead('listPlatforms', undefined, { enabled: mode === 'add' });
  const registriesQuery = useRead('listRegistries');
  const buildsQuery = useRead('listBuildProjects');
  const { data: resourceBindingLookupData } = useRead('lookup', {
    query: {
      TargetResourceType: LookupResourceType.ResourceBinding,
      SourceResourceType: mode === 'edit' ? LookupResourceType.SwarmService : undefined,
      SourceResourceId: mode === 'edit' ? id : undefined,
    },
  });
  const { data: duplicateDraftData, isFetching: isDuplicateDraftLoading } = useRead(
    'getSwarmServiceDuplicateDraft',
    { id: duplicateFrom ?? '' },
    { enabled: mode === 'add' && !!duplicateFrom },
  );
  const { data: adoptionDraftData, isFetching: isAdoptionDraftLoading } = useRead(
    'getSwarmServiceAdoptionDraft',
    { platformId: requestedPlatformId, resourceId: adoptFrom ?? '' },
    { enabled: mode === 'add' && !!requestedPlatformId && !!adoptFrom },
  );
  const { hasCapability: hasLicenseCapability } = useLicenseEntitlements();
  const operationalGuardrailsEnabled = hasLicenseCapability(LicenseCapability.OperationalGuardrails);
  const automatedOperationsEnabled = hasLicenseCapability(LicenseCapability.AutomatedOperations);
  const beforeFirstApply = !!adoptFrom || !!resource?.isAdopted;
  const licensedUpdateBehaviors = useMemo(
    () => ({
      ...updateBehaviors,
      [UpdateBehavior.AutoDeploy]: {
        ...updateBehaviors[UpdateBehavior.AutoDeploy],
        disabled: beforeFirstApply || !operationalGuardrailsEnabled,
        requiredLicense: !operationalGuardrailsEnabled ? ('Team' as const) : undefined,
      },
    }),
    [beforeFirstApply, operationalGuardrailsEnabled],
  );

  const swarmPlatforms = useMemo(
    () => (platformsQuery.data?.data.platforms ?? []).filter((item) => item.type === PlatformType.DockerSwarm),
    [platformsQuery.data?.data.platforms],
  );
  const registries = useMemo(
    () => registriesQuery.data?.data.registries ?? [],
    [registriesQuery.data?.data.registries],
  );
  const builds = useMemo(() => buildsQuery.data?.data.projects ?? [], [buildsQuery.data?.data.projects]);
  const duplicateDraft = duplicateDraftData?.data;
  const adoptionDraft = adoptionDraftData?.data;
  const duplicateWarnings = duplicateDraft?.warnings ?? [];
  const copyReview = useConfigurationCopyReview<FormValue>({
    title: 'Review Swarm service copy',
    sourceName: duplicateDraft?.draft.duplicateSource?.resourceName ?? '',
    describe: (payload) => ({
      name: payload.name,
      warning:
        'Local volumes stay on their Swarm nodes. Check mount paths, placement, networks, ports, bindings and credentials before deploying.',
      details: !!payload.spec?.mounts?.length && (
        <ul aria-label="Volume mounts" className="space-y-1 font-mono text-xs">
          {payload.spec.mounts.map((mount) => (
            <li key={mount.target}>
              {mount.source || 'Anonymous storage'} → {mount.target}
            </li>
          ))}
        </ul>
      ),
    }),
  });
  const adoptionIssues = adoptionDraft?.issues ?? [];
  const latest = useMemo<FormValue>(
    () => ({
      name: resource?.name ?? '',
      description: resource?.description ?? '',
      platformId:
        resource?.platformId ??
        (swarmPlatforms.some((item) => item.id === requestedPlatformId)
          ? requestedPlatformId
          : (swarmPlatforms[0]?.id ?? '')),
      spec: resource?.spec ?? defaultSpec(),
      tagIds: resource?.tags.map((tag) => tag.id) ?? [],
      rowVersion: resource?.rowVersion,
    }),
    [requestedPlatformId, resource, swarmPlatforms],
  );
  const { original, stale } = useWorkloadDraft(
    mode === 'edit' ? id : undefined,
    latest,
    Object.keys(update).length > 0,
  );

  useEffect(() => {
    if (!duplicateFrom || !duplicateDraft?.draft || duplicateDraftLoadedRef.current === duplicateFrom) return;

    duplicateDraftLoadedRef.current = duplicateFrom;
    setUpdate(duplicateDraft.draft as Partial<FormValue>);
  }, [duplicateFrom, duplicateDraft?.draft]);

  useEffect(() => {
    if (!adoptFrom || !adoptionDraft?.draft || adoptionDraftLoadedRef.current === adoptFrom) return;

    adoptionDraftLoadedRef.current = adoptFrom;
    setUpdate(adoptionDraft.draft as Partial<FormValue>);
  }, [adoptFrom, adoptionDraft?.draft]);

  const resolveAdoptionConfirmation = useCallback(
    (confirmed: boolean) => {
      const resolver = adoptionConfirmationResolver.current;
      adoptionConfirmationResolver.current = null;
      setAdoptionConfirmationOpen(false);
      resolver?.(confirmed);
    },
    [setAdoptionConfirmationOpen],
  );
  const confirmAdoption = useCallback(
    () =>
      new Promise<boolean>((resolve) => {
        adoptionConfirmationResolver.current = resolve;
        setAdoptionConfirmationOpen(true);
      }),
    [setAdoptionConfirmationOpen],
  );

  const currentSpec = { ...original.spec, ...(update.spec ?? {}) } as SwarmServiceSpec;
  const { healthCheck, restartPolicy, updatePolicy } = currentSpec;
  const canViewResourceBindings = resource?.capabilities?.canViewResourceBindings;
  const sopsActor = useUploadedEnvironmentActor(
    !disabled && !adoptFrom && !duplicateFrom && (mode === 'add' || !!canViewResourceBindings),
    mode === 'add' ? 'SwarmService' : undefined,
  );
  const currentPlatformId = String(update.platformId ?? original.platformId ?? '');
  const inventoryArgs = useMemo(() => ({ platformId: currentPlatformId }), [currentPlatformId]);
  const networksQuery = useRead('listSwarmNetworks', inventoryArgs, { enabled: !!currentPlatformId });
  const secretsQuery = useRead('listSwarmSecrets', inventoryArgs, { enabled: !!currentPlatformId });
  const configsQuery = useRead('listSwarmConfigs', inventoryArgs, { enabled: !!currentPlatformId });
  const networkItems = useMemo(() => networksQuery.data?.data.items ?? [], [networksQuery.data?.data.items]);
  const networks = useMemo(
    () => getServiceNetworkOptions(networkItems, currentSpec.networkIds),
    [currentSpec.networkIds, networkItems],
  );
  const selectedIngressNetworks = useMemo(
    () => networkItems.filter((network) => network.isIngress && currentSpec.networkIds?.includes(network.id)),
    [currentSpec.networkIds, networkItems],
  );
  const secretOptions = useMemo(
    () => (secretsQuery.data?.data.items ?? []).map((secret) => ({ id: secret.id, name: secret.name })),
    [secretsQuery.data?.data.items],
  );
  const configOptions = useMemo(
    () => (configsQuery.data?.data.items ?? []).map((config) => ({ id: config.id, name: config.name })),
    [configsQuery.data?.data.items],
  );
  const configurationNames = useMemo(
    () => (resourceBindingLookupData?.data ?? EMPTY_RESOURCE_BINDING_LOOKUP).map((entry) => entry.name).sort(),
    [resourceBindingLookupData?.data],
  );
  const imageType = currentSpec.image.$type ?? 'External';
  const updateBehaviorUnavailable =
    imageType !== 'External' ||
    (currentSpec.image as SwarmServiceImageInfoSwarmExternalImage).imageTag?.includes('@') === true;
  const updateBehaviorWarning =
    imageType === 'Build'
      ? 'Build images do not support registry update checks.'
      : 'Auto update is unavailable for an image pinned by digest.';

  const { save, isPending } = useSaveResource<FormValue, any>({
    mode,
    basePath: currentPlatformId ? `platforms/${currentPlatformId}/services` : 'swarm-services',
    entityName: 'Swarm Service',
    onRefresh: () => reconcile(),
    onCreate: (payload) => {
      if (adoptFrom && adoptionDraft) {
        return adopt.mutateAsync({
          platformId: currentPlatformId,
          resourceId: adoptFrom,
          data: toAdoptInput(payload, adoptionDraft.previewFingerprint),
        });
      }
      const data = toCreateInput(payload);
      return data.spec.sops?.content ? create.savePrivate({ data }) : create.mutateAsync({ data });
    },
    onUpdate: async (payload) => {
      const sops = update.spec?.sops;
      const data = {
        spec: prepareSwarmServiceSpecForWrite({ ...payload.spec, sops }),
        rowVersion: original.rowVersion!,
      };
      const save = sops?.content ? updateService.savePrivate : updateService.mutateAsync;
      const result = await save({ id: id!, data });
      const previous = original.spec?.sops?.credentialId;
      if (sops !== undefined && previous) void invalidateCredentials(queryClient, [previous]);
      return result;
    },
  });

  const schema = useMemo(
    () => ({
      general: defineSection<FormValue>({
        title: '',
        items: [
          ...(mode === 'add'
            ? [
                defineField<FormValue, 'platformId'>({
                  key: 'platformId',
                  navigation: { icon: CitadelIcons.Platform },
                  label: 'Platform',
                  required: true,
                  disabled: !!adoptFrom,
                  validate: (value) => (value ? null : 'A Swarm platform is required.'),
                  render: (value, set) => (
                    <ResourceSelectorField
                      sourceType={LookupResourceType.SwarmService}
                      targetType={LookupResourceType.Platform}
                      selected={value}
                      items={swarmPlatforms}
                      onSelect={(selected) => set({ platformId: selected?.id ?? '' })}
                      placeholder="Select Swarm platform"
                      allowClear={false}
                    />
                  ),
                }),
                resourceDetails({
                  namePlaceholder: 'e.g. production-web',
                  disabled,
                  validateName: (value) => (String(value ?? '').trim() ? null : 'Name is required.'),
                }),
              ]
            : []),
          ...schedulingFields(currentSpec.schedulingMode, !!resource?.dockerServiceId),
          defineGroupField<FormValue>({
            id: 'image',
            navigation: { icon: CitadelIcons.Image },
            label: 'Image',
            items: [
              defineField<FormValue, 'spec.image.$type'>({
                key: 'spec.image.$type',
                label: 'Image',
                ariaLabel: 'Image Source',
                required: true,
                disabled: !!adoptFrom,
                render: (value, set) => (
                  <ItemSelector
                    value={value}
                    segmented
                    collection={imageSources}
                    onChange={(source: 'External' | 'Build') =>
                      set((previous) => ({
                        spec: {
                          ...previous.spec!,
                          updateBehavior: source === 'Build' ? UpdateBehavior.Disabled : previous.spec?.updateBehavior,
                          webhook: source === 'Build' ? null : previous.spec?.webhook,
                          image:
                            source === 'Build'
                              ? { $type: 'Build', buildProjectId: '' }
                              : { $type: 'External', registryId: '', imageTag: '' },
                        },
                      }))
                    }
                  />
                ),
              }),
              imageType === 'External'
                ? defineRowField<FormValue>({
                    id: 'external-image',
                    columns: 'narrow-first',
                    fields: [
                      defineField<FormValue, 'spec.image.registryId'>({
                        key: 'spec.image.registryId',
                        label: 'Container Registry',
                        required: true,
                        validate: (value) =>
                          registries.some((registry) => registry.id === value)
                            ? null
                            : 'Container registry is required.',
                        render: (value, set) => (
                          <ResourceSelectorField
                            sourceType={LookupResourceType.SwarmService}
                            targetType={LookupResourceType.Registry}
                            selected={value}
                            items={registries}
                            className="w-full max-w-lg"
                            onSelect={(selected) =>
                              set((previous) => ({
                                spec: {
                                  ...previous.spec!,
                                  image: {
                                    ...((previous.spec?.image as SwarmServiceImageInfoSwarmExternalImage) ?? {}),
                                    $type: 'External',
                                    registryId: selected?.id ?? '',
                                  } satisfies SwarmServiceImageInfoSwarmExternalImage,
                                },
                              }))
                            }
                            placeholder="Select Container Registry"
                            allowClear={false}
                          />
                        ),
                      }),
                      defineField<FormValue, 'spec.image.imageTag'>({
                        key: 'spec.image.imageTag',
                        label: 'Image Reference',
                        required: true,
                        description: 'Use a tag or digest.',
                        validate: (value) => (String(value ?? '').trim() ? null : 'Image reference is required.'),
                        render: (value, set) => {
                          const tag = beforeFirstApply && value?.match(/^([^@]+:[\w.-]+)@sha256:[0-9a-f]{64}$/)?.[1];
                          const setImage = (imageTag: string) =>
                            set((previous) => ({
                              spec: {
                                ...previous.spec!,
                                ...(imageTag.includes('@') &&
                                  updateSettings(
                                    UpdateBehavior.Disabled,
                                    previous.spec?.webhook ?? original.spec?.webhook,
                                  )),
                                image: {
                                  ...((previous.spec?.image as SwarmServiceImageInfoSwarmExternalImage) ?? {}),
                                  $type: 'External',
                                  imageTag,
                                } satisfies SwarmServiceImageInfoSwarmExternalImage,
                              },
                            }));
                          return (
                            <div className="flex items-center gap-2">
                              <FieldInput
                                value={value}
                                className="min-w-0 max-w-full"
                                placeholder="e.g. nginx:latest"
                                onChange={setImage}
                              />
                              {tag && (
                                <Button
                                  type="button"
                                  variant="outline"
                                  disabled={disabled}
                                  onClick={() => setImage(tag)}>
                                  Track tag
                                </Button>
                              )}
                            </div>
                          );
                        },
                      }),
                    ],
                  })
                : defineField<FormValue, 'spec.image.buildProjectId'>({
                    key: 'spec.image.buildProjectId',
                    label: 'Build',
                    required: true,
                    inlineDescription: true,
                    description: 'Deploy the latest successful image from this project.',
                    validate: (value) => (value ? null : 'Build is required.'),
                    render: (value, set) => (
                      <ResourceSelectorField
                        sourceType={LookupResourceType.SwarmService}
                        targetType={LookupResourceType.Build}
                        selected={value}
                        items={builds}
                        onSelect={(selected) =>
                          set((previous) => ({
                            spec: {
                              ...previous.spec!,
                              image: {
                                ...((previous.spec?.image as SwarmServiceImageInfoSwarmBuildImage) ?? {}),
                                $type: 'Build',
                                buildProjectId: selected?.id ?? '',
                              } satisfies SwarmServiceImageInfoSwarmBuildImage,
                              updateBehavior: UpdateBehavior.Disabled,
                            },
                          }))
                        }
                        placeholder="Select Build"
                        allowClear={false}
                      />
                    ),
                  }),
            ],
          }),
          defineGroupField<FormValue>({
            id: 'networks',
            navigation: { icon: CitadelIcons.Network, count: currentSpec.networkIds?.length },
            label: 'Networks',
            title: 'Networking',
            items: [
              defineField<FormValue, 'spec.networkIds'>({
                key: 'spec.networkIds',
                label: 'Overlay Networks',
                render: (value, set) => (
                  <div className="flex flex-col gap-2">
                    <MultiResourceSelectorField
                      sourceType={LookupResourceType.SwarmService}
                      targetType={LookupResourceType.Network}
                      selected={value ?? []}
                      items={networks}
                      onSelect={(selected) =>
                        set((previous) => ({
                          spec: { ...previous.spec!, networkIds: selected.map((network) => network.id) },
                        }))
                      }
                      className="min-h-(--control-height)"
                      placeholder="Select networks"
                    />
                    {selectedIngressNetworks.length > 0 && (
                      <AlertMessage type="warning" title="Remove the ingress network">
                        Docker attaches this reserved network automatically. Remove it and save the Service before
                        applying.
                      </AlertMessage>
                    )}
                  </div>
                ),
              }),
              defineField<FormValue, 'spec.ports'>({
                key: 'spec.ports',
                label: 'Published Ports',
                description: 'Ingress uses the routing mesh. Host publishes only on nodes running a task.',
                validate: validatePorts,
                render: (value, set) => (
                  <ServicePortsField
                    value={value ?? []}
                    disabled={disabled}
                    onChange={(ports) => set((previous) => ({ spec: { ...previous.spec!, ports } }))}
                  />
                ),
              }),
            ],
          }),
          defineGroupField<FormValue>({
            id: 'storage',
            navigation: { icon: CitadelIcons.Volume },
            label: 'Storage',
            title: 'Storage',
            items: [
              defineField<FormValue, 'spec.mounts'>({
                key: 'spec.mounts',
                label: 'Mounts',
                description: 'Bind paths must exist on every eligible node. Local-driver volumes are node-local.',
                validate: validateMounts,
                render: (value, set) => (
                  <ServiceMountsField
                    value={value ?? []}
                    disabled={disabled}
                    onChange={(mounts) => set((previous) => ({ spec: { ...previous.spec!, mounts } }))}
                  />
                ),
              }),
              defineField<FormValue, 'spec.secrets'>({
                key: 'spec.secrets',
                label: 'Secrets',
                inlineDescription: true,
                description: 'Mount a Swarm secret in each task.',
                render: (value, set) => (
                  <ServiceReferencesField
                    kind="secret"
                    resources={secretOptions}
                    value={value ?? []}
                    disabled={disabled || secretsQuery.isLoading}
                    onChange={(secrets) =>
                      set((previous) => ({
                        spec: { ...previous.spec!, secrets: secrets as SwarmServiceSecretReference[] },
                      }))
                    }
                  />
                ),
              }),
            ],
          }),
          defineField<FormValue, 'spec.environment'>({
            key: 'spec.environment',
            navigation: { icon: Braces, count: currentSpec.environment?.length },
            label: 'Environment',
            render: (value, set) => (
              <WorkloadEnvironment
                value={value ?? []}
                saved={original.spec?.environment}
                resource="Service"
                names={configurationNames}
                lookup={resourceBindingLookupData?.data}
                disabled={disabled}
                canLoad={!adoptFrom && !duplicateFrom}
                sops={canViewResourceBindings || sopsActor ? currentSpec.sops : undefined}
                savedPreview={
                  sopsActor && id && currentSpec.sops?.revision
                    ? { actor: sopsActor, id, revision: currentSpec.sops.revision }
                    : undefined
                }
                onEncrypted={
                  sopsActor ? (sops) => set((previous) => ({ spec: { ...previous.spec!, sops } })) : undefined
                }
                onChange={(environment) => set((previous) => ({ spec: { ...previous.spec!, environment } }))}
              />
            ),
          }),
          defineGroupField<FormValue>({
            id: 'files',
            navigation: {
              icon: Files,
              count: (currentSpec.configFiles?.length ?? 0) + (currentSpec.configs?.length ?? 0),
            },
            label: 'Configuration Files',
            title: 'Configuration Files',
            items: [
              defineField<FormValue, 'spec.configFiles'>({
                key: 'spec.configFiles',
                ignoreFormDisabled: true,
                label: 'Managed files',
                render: (value, set) => (
                  <ManagedFiles
                    lookup={resourceBindingLookupData?.data}
                    saved={original.spec?.configFiles}
                    files={value}
                    disabled={disabled || !!duplicateFrom || !!adoptFrom}
                    onChange={(configFiles) => set((prev) => ({ spec: { ...prev.spec!, configFiles } }))}
                  />
                ),
              }),
              defineField<FormValue, 'spec.configs'>({
                key: 'spec.configs',
                label: 'Configs',
                inlineDescription: true,
                description: 'Mount a Swarm config in each task.',
                render: (value, set) => (
                  <ServiceReferencesField
                    kind="config"
                    resources={configOptions}
                    value={value ?? []}
                    disabled={disabled || configsQuery.isLoading}
                    onChange={(configs) =>
                      set((previous) => ({
                        spec: { ...previous.spec!, configs: configs as SwarmServiceConfigReference[] },
                      }))
                    }
                  />
                ),
              }),
            ],
          }),
          defineField<FormValue, 'spec.updateBehavior'>({
            key: 'spec.updateBehavior',
            navigation: {
              icon: CitadelIcons.Updates,
              enabled:
                currentSpec.updateBehavior === UpdateBehavior.Notify ||
                currentSpec.updateBehavior === UpdateBehavior.AutoDeploy,
            },
            label: 'Auto Update',
            inlineDescription: !updateBehaviorUnavailable,
            description: updateBehaviorUnavailable
              ? updateBehaviorWarning
              : duplicateFrom
                ? 'Configure auto update after creating the copy.'
                : beforeFirstApply
                  ? 'Notifications need a matching Docker tag and digest. Apply once to enable automatic deployments.'
                  : 'Choose how to handle changes to the configured image tag.',
            render: (value, set) => (
              <ItemSelector
                value={value}
                disabled={!!duplicateFrom || updateBehaviorUnavailable}
                collection={licensedUpdateBehaviors}
                onChange={(updateBehavior: UpdateBehavior) =>
                  set((previous) => ({
                    spec: {
                      ...previous.spec!,
                      ...updateSettings(updateBehavior, previous.spec?.webhook ?? original.spec?.webhook),
                    },
                  }))
                }
              />
            ),
          }),
        ],
      }),
      Advanced: advancedSection({
        originalResources: original.spec?.resources,
        disabled,
        imageType,
        automatedOperationsEnabled,
        id,
        duplicateFrom,
        healthCheck,
        restartPolicy,
        updatePolicy,
      }),
    }),
    [
      duplicateFrom,
      builds,
      adoptFrom,
      beforeFirstApply,
      automatedOperationsEnabled,
      configurationNames,
      configOptions,
      configsQuery.isLoading,
      healthCheck,
      restartPolicy,
      currentSpec.schedulingMode,
      currentSpec.networkIds?.length,
      currentSpec.environment?.length,
      currentSpec.sops,
      canViewResourceBindings,
      sopsActor,
      currentSpec.configFiles?.length,
      currentSpec.configs?.length,
      currentSpec.updateBehavior,
      updatePolicy,
      disabled,
      imageType,
      id,
      licensedUpdateBehaviors,
      mode,
      networks,
      registries,
      resource?.dockerServiceId,
      selectedIngressNetworks.length,
      secretOptions,
      secretsQuery.isLoading,
      swarmPlatforms,
      updateBehaviorUnavailable,
      updateBehaviorWarning,
      original.spec?.resources,
      original.spec?.configFiles,
      original.spec?.environment,
      original.spec?.webhook,
      resourceBindingLookupData?.data,
    ],
  );

  const formDraftKey = adoptFrom
    ? `swarm-service:adopt:${adoptFrom}`
    : duplicateFrom
      ? `swarm-service:duplicate:${duplicateFrom}`
      : `SwarmService:${id ?? 'new'}`;

  return (
    <div className="flex flex-col gap-3">
      {duplicateFrom && (
        <AlertMessage type="info" title={isDuplicateDraftLoading ? 'Loading duplicate draft' : 'Duplicate draft'}>
          No Service has been created yet. Review the copied configuration, then save it to create the Service.
        </AlertMessage>
      )}
      {duplicateWarnings.map((warning) => (
        <AlertMessage key={warning} type="warning" title="Review required">
          {warning}
        </AlertMessage>
      ))}
      {adoptFrom && (
        <AlertMessage type="info" title={isAdoptionDraftLoading ? 'Inspecting Service' : 'Adopt Service'}>
          Citadel will not change Docker now. Review the imported configuration and select the registry used by the
          current image.
        </AlertMessage>
      )}
      {adoptionIssues.map((issue) => (
        <AlertMessage key={issue.code} type="warning" title="Review required">
          {issue.message}
        </AlertMessage>
      ))}
      {stale && !isPending && (
        <AlertMessage type="warning" title="Configuration changed">
          Your edits are still open. Copy them before discarding the draft to load the latest version.
        </AlertMessage>
      )}
      <FormShell
        showValidationLink={mode === 'edit'}
        schema={schema}
        original={original}
        update={update}
        setUpdate={setUpdate}
        prepareDraft={withoutSops}
        preparePreview={previewWorkload}
        normalizeUpdate={(patch) => normalizeWorkloadUpdate(patch, original)}
        onReset={() => setUpdate({})}
        onSave={save}
        pending={isPending}
        disabled={disabled}
        mode={mode}
        saveDisabled={
          stale ||
          (!!duplicateFrom && (isDuplicateDraftLoading || !duplicateDraft)) ||
          (!!adoptFrom && (isAdoptionDraftLoading || !adoptionDraft))
        }
        saveLabel={adoptFrom ? 'Adopt Service' : duplicateFrom ? 'Review & create' : undefined}
        confirmSave={adoptFrom ? confirmAdoption : duplicateFrom ? copyReview.confirmSave : undefined}
        draftKey={duplicateFrom ? undefined : formDraftKey}
        draftVersion={original.rowVersion}
      />
      {copyReview.review}
      <ActionWithDialog
        renderTrigger={false}
        open={adoptionConfirmationOpen}
        onOpenChange={(open) => !open && resolveAdoptionConfirmation(false)}
        name={adoptionDraft?.source.name ?? ''}
        title="Adopt"
        icon={<PackagePlus className="h-4 w-4" />}
        disabled={!adoptionDraft}
        onClick={() => resolveAdoptionConfirmation(true)}
        description="Citadel will manage this existing Docker Swarm Service without changing it now. Future Apply operations will update the same Service from the reviewed configuration."
      />
    </div>
  );
};

const validatePorts = (
  value: Array<{ targetPort: number | string; publishedPort?: number | string | null }> | undefined,
) =>
  value?.some(
    (port) =>
      Number(port.targetPort) < 1 ||
      Number(port.targetPort) > 65535 ||
      (port.publishedPort != null && (Number(port.publishedPort) < 1 || Number(port.publishedPort) > 65535)),
  )
    ? 'Ports must be between 1 and 65535.'
    : null;

const validateMounts = (value: Array<{ source: string; target: string }> | undefined) =>
  value?.some((mount) => !mount.source.trim() || !mount.target.trim())
    ? 'Every mount requires a source and target.'
    : null;

const toCreateInput = (value: FormValue): CreateSwarmServiceInput => ({
  name: value.name.trim(),
  description: value.description?.trim() || null,
  platformId: value.platformId,
  spec: prepareSwarmServiceSpecForWrite(value.spec),
  tagIds: value.tagIds,
  duplicateSource: value.duplicateSource,
});

const toAdoptInput = (value: FormValue, previewFingerprint: string): AdoptSwarmServiceInput => ({
  name: value.name.trim(),
  description: value.description?.trim() || null,
  spec: prepareSwarmServiceSpecForWrite(value.spec),
  previewFingerprint,
  tagIds: value.tagIds,
});

type SwarmServiceImageInfoSwarmBuildImage = Extract<SwarmServiceImageInfo, { $type: 'Build' }>;
type SwarmServiceImageInfoSwarmExternalImage = Extract<SwarmServiceImageInfo, { $type: 'External' }>;
