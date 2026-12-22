import { FolderOpen, Info, LoaderCircle, TriangleAlert } from 'lucide-react';
import { executionSection, scheduleSection } from './execution';
import { resourceDetails } from '@/components/custom/resource-details';
import { CitadelIcons } from '@/lib/icons';
import { useReconcileBackupPolicy } from '../cache';
import {
  BackupCoverageStatus,
  BackupSourceSpec,
  BackupRepositorySpec,
  BackupExecutionLocation,
  BackupPolicyInput,
  BackupPolicyView,
  BackupRepositoryType,
  BackupRepositoryView,
  WebhookConfig,
  LicenseCapability,
  VolumeView,
  LookupResourceType,
  PlatformConnectorType,
  PlatformType,
  PlatformView,
  UpdateBackupPolicyInput,
  VolumeBackupConsistency,
} from '@/api/generated/api.types';
import { ResourceSelectorField } from '@/components/custom/common';
import {
  FieldNumber,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FormShell,
  ItemSelector,
} from '@/components/custom/form-builder';
import { normalizeRunWebhook } from '@/components/custom/run-webhook';
import { WorkloadSourcePreview } from './workload-source-preview';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { byteTransform } from '@/lib/bytes.helper';
import { useMutate, useRead, useSaveResource } from '@/lib/hooks';
import { useQueryClient } from '@tanstack/react-query';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { useParams, useSearchParams } from 'react-router';
import { backupReturnPath, backupSourceFromSearch } from '../navigation';
import { invalidatePolicyCoverage, sourceKey } from '../coverage';
import { useBackupRepositoriesGroup } from '@/features/backup-repositories/hooks/useBackupRepositoriesGroup';

export type BackupPolicyFormValue = Omit<BackupPolicyInput, 'runAsActorId'> & {
  id?: string;
  runAsActorId?: string | null;
  scheduleEnabled: boolean;
  webhook: WebhookConfig | null;
  tagIds?: string[] | null;
};

const EMPTY_BACKUP_REPOSITORIES: BackupRepositoryView[] = [];

const sourceTypes = {
  Deployment: {
    label: 'Deployment storage',
    icon: CitadelIcons.Deployment,
    group: 'Application storage',
    description:
      'Back up declared named volumes and supported bind mounts discovered from this deployment. Host paths require platform write access.',
  },
  Stack: {
    label: 'Stack storage',
    icon: CitadelIcons.Stack,
    group: 'Application storage',
    description:
      'Back up applied Docker volumes and supported bind mounts used by this stack. Host paths require platform write access.',
  },
  SwarmService: {
    label: 'Swarm service storage',
    icon: CitadelIcons.SwarmService,
    group: 'Application storage',
    description:
      'Back up local Docker volumes and supported bind mounts on the nodes running this service’s current tasks. Host paths require platform write access.',
  },
  DockerVolume: {
    label: 'Docker volume',
    icon: CitadelIcons.Volume,
    group: 'Individual storage',
    description: 'Back up one named or anonymous Docker volume.',
  },
  BindMount: {
    label: 'Host file or directory',
    icon: FolderOpen,
    group: 'Individual storage',
    description: 'Back up a specific path on the selected host. Requires write access to the platform.',
  },
  CitadelSystem: {
    label: 'Citadel system',
    icon: CitadelIcons.Instance,
    group: 'System recovery',
    description: "Back up Citadel's database and recovery keys.",
  },
} as const;

const workloadSources = {
  Stack: {
    kind: 'Stack',
    key: 'source.stackId',
    label: 'Stack',
    description: 'Stack whose resolved Docker volumes will be backed up together.',
    create: (stackId = '') => ({ $type: 'Stack', stackId }) as const,
  },
  Deployment: {
    kind: 'Deployment',
    key: 'source.deploymentId',
    label: 'Deployment',
    description: 'Deployment whose declared named volumes will be backed up together.',
    create: (deploymentId = '') => ({ $type: 'Deployment', deploymentId }) as const,
  },
  SwarmService: {
    kind: 'SwarmService',
    key: 'source.swarmServiceId',
    label: 'Swarm Service',
    description: 'Managed Swarm Service whose current task Volumes will be backed up.',
    create: (swarmServiceId = '') => ({ $type: 'SwarmService', swarmServiceId }) as const,
  },
} as const;

const applicationSourceTypes = Object.fromEntries(
  Object.entries(sourceTypes).filter(([type]) => type !== 'CitadelSystem'),
);

const consistencyTypes = {
  Live: {
    label: 'Live',
    description: 'Run Restic without stopping containers that use the volume.',
  },
  StopAttachedContainers: {
    label: 'Stop attached containers (unavailable)',
    description: 'Not supported. Use Live and prepare application consistency separately.',
    disabled: true,
  },
} as const;

const emptyPolicy = (): BackupPolicyFormValue => ({
  name: '',
  description: '',
  source: createSource('CitadelSystem'),
  backupRepositoryId: '',
  enabled: true,
  scheduleEnabled: false,
  cron: '',
  timeZone: 'UTC',
  webhook: { enabled: false },
  keepLastSuccessful: 14,
  timeoutSeconds: 1800,
  alertOnFailure: true,
  runAsActorId: null,
  tagIds: [],
});

export function BackupPolicyForm({
  mode,
  resource,
  disabled,
  metadataChanged,
}: {
  mode: 'add' | 'edit';
  resource?: BackupPolicyView;
  disabled?: boolean;
  metadataChanged?: boolean;
}) {
  const { id } = useParams();
  const [search] = useSearchParams();
  const returnTo = backupReturnPath(search);
  const initialSource = useMemo(() => (mode === 'add' ? backupSourceFromSearch(search) : undefined), [mode, search]);
  const draftId = id ?? (initialSource ? `new:${sourceKey(initialSource)}` : 'new');
  const queryClient = useQueryClient();
  const reconcile = useReconcileBackupPolicy();
  const createPolicy = useMutate('createBackupPolicy', { onSuccess: () => reconcile() });
  const updatePolicy = useMutate('updateBackupPolicy', { onSuccess: (_, { id }) => reconcile(id) });
  const [update, setUpdate] = useState<Partial<BackupPolicyFormValue>>({});
  const { data: profileResponse } = useRead('getCurrentProfile');
  const isAdministrator = profileResponse?.data.authorization.isAdministrator === true;
  const availableSourceTypes = mode === 'add' && !isAdministrator ? applicationSourceTypes : sourceTypes;
  const { hasCapability: hasLicenseCapability } = useLicenseEntitlements();
  const automatedOperationsEnabled = hasLicenseCapability(LicenseCapability.AutomatedOperations);

  const original = useMemo(() => {
    const value = toFormValue(resource);
    if (mode === 'add' && !isAdministrator) value.source = createSource('Deployment');
    return initialSource ? { ...value, source: initialSource } : value;
  }, [resource, initialSource, mode, isAdministrator]);
  const currentSource = useMemo(() => mergeSource(original.source, update.source), [original.source, update.source]);
  const currentSourceType = currentSource.$type ?? 'CitadelSystem';
  const currentScheduleEnabled = update.scheduleEnabled ?? original.scheduleEnabled;
  const currentPlatformId =
    currentSource.$type === 'DockerVolume' || currentSource.$type === 'BindMount'
      ? String(currentSource.platformId ?? '')
      : '';
  const currentStackId = currentSource.$type === 'Stack' ? currentSource.stackId : '';
  const currentDeploymentId = currentSource.$type === 'Deployment' ? currentSource.deploymentId : '';
  const currentSwarmServiceId = currentSource.$type === 'SwarmService' ? currentSource.swarmServiceId : '';
  const volumeListArgs = useMemo(() => ({ platformId: currentPlatformId, query: {} }), [currentPlatformId]);
  const volumeList = useRead('listVolumes', volumeListArgs, {
    enabled: currentSourceType === 'DockerVolume' && Boolean(currentPlatformId),
  });
  const stackPreviewArgs = useMemo(() => ({ stackId: currentStackId }), [currentStackId]);
  const stackPreview = useRead('getStackBackupSourcePreview', stackPreviewArgs, {
    enabled: currentSourceType === 'Stack' && Boolean(currentStackId),
  });
  const deploymentPreviewArgs = useMemo(() => ({ deploymentId: currentDeploymentId }), [currentDeploymentId]);
  const deploymentPreview = useRead('getDeploymentBackupSourcePreview', deploymentPreviewArgs, {
    enabled: currentSourceType === 'Deployment' && Boolean(currentDeploymentId),
  });
  const swarmServicePreviewArgs = useMemo(() => ({ id: currentSwarmServiceId }), [currentSwarmServiceId]);
  const swarmServicePreview = useRead('getSwarmServiceBackupSourcePreview', swarmServicePreviewArgs, {
    enabled: currentSourceType === 'SwarmService' && Boolean(currentSwarmServiceId),
  });
  const backupRepositories = useBackupRepositoriesGroup();
  const currentBackupRepositoryId = update.backupRepositoryId ?? original.backupRepositoryId;
  const repositories = backupRepositories.repositories ?? EMPTY_BACKUP_REPOSITORIES;
  const selectedRepository = useMemo(
    () => repositories.find((repository) => repository.id === currentBackupRepositoryId),
    [repositories, currentBackupRepositoryId],
  );
  const workload =
    currentSourceType === 'Stack' || currentSourceType === 'Deployment' || currentSourceType === 'SwarmService'
      ? workloadSources[currentSourceType]
      : undefined;
  const preview =
    workload &&
    { Stack: stackPreview, Deployment: deploymentPreview, SwarmService: swarmServicePreview }[workload.kind];
  const previewData = preview?.data?.data;
  const previewLoading = Boolean(preview?.isLoading || preview?.isFetching);
  const currentSourcePlatformId =
    currentSourceType === 'DockerVolume' || currentSourceType === 'BindMount'
      ? currentPlatformId
      : previewData?.platformId;
  const sourcePlatformArgs = useMemo(() => ({ id: currentSourcePlatformId ?? '' }), [currentSourcePlatformId]);
  const sourcePlatform = useRead('getPlatfom', sourcePlatformArgs, { enabled: Boolean(currentSourcePlatformId) });
  const isSwarmSourcePlatform = sourcePlatform.data?.data.type === PlatformType.DockerSwarm;
  const bindNodesArgs = useMemo(() => ({ platformId: currentPlatformId }), [currentPlatformId]);
  const bindNodes = useRead('listSwarmNodes', bindNodesArgs, {
    enabled: currentSourceType === 'BindMount' && Boolean(currentPlatformId) && isSwarmSourcePlatform,
  });
  const repositoryCompatibilityMessage = getRepositoryCompatibilityMessage(
    currentSourceType,
    selectedRepository,
    sourcePlatform.data?.data,
    currentSourcePlatformId,
  );

  const refreshData = useCallback(() => {
    localStorage.removeItem(`backup-policy:${draftId}`);
    void invalidatePolicyCoverage(queryClient);
  }, [draftId, queryClient]);

  useEffect(() => {
    if (!metadataChanged) return;
    refreshData();
  }, [metadataChanged, refreshData]);

  const { save: handleSave, isPending } = useSaveResource<BackupPolicyFormValue, any>({
    mode,
    basePath: 'backup-policies',
    entityName: 'Backup policy',
    getCreatedPath: (policyId) =>
      `/backup-policies/edit/${policyId}${returnTo ? `?${new URLSearchParams({ returnTo })}` : ''}`,
    onCreate: (payload) => createPolicy.mutateAsync({ data: toCreateInput(payload) } as any),
    onUpdate: (payload) => updatePolicy.mutateAsync({ id: id!, data: toUpdateInput(payload, update) } as any),
    onRefresh: refreshData,
  });

  const schema = useMemo(
    () => ({
      Config: defineSection<BackupPolicyFormValue>({
        title: '',
        items: [
          ...(mode === 'add'
            ? [
                resourceDetails({
                  nameHint: 'Unique name for this backup policy.',
                  namePlaceholder: 'daily-citadel-backup',
                  disabled,
                  validateName: (value) => (!String(value ?? '').trim() ? 'Name is required' : null),
                }),
              ]
            : []),

          defineGroupField<BackupPolicyFormValue>({
            id: 'source',
            navigation: { icon: sourceTypes[currentSourceType].icon },
            label: 'Source',
            description:
              mode === 'edit' && resource?.firstSuccessfulRunAt
                ? 'The source is locked after the first successful run.'
                : undefined,
            items: [
              defineField<BackupPolicyFormValue, 'source.$type'>({
                key: 'source.$type',
                label: 'Back up',
                required: true,
                disabled: isSourceLocked(resource),
                render: (value, set) => (
                  <div className="flex max-w-2xl flex-col gap-2">
                    <ItemSelector
                      value={value ?? 'CitadelSystem'}
                      collection={availableSourceTypes}
                      descriptionPlacement="below"
                      disabled={disabled || isSourceLocked(resource)}
                      onChange={(nextType: BackupSourceSpec['$type']) => set({ source: createSource(nextType) })}
                    />
                    {currentSourceType === 'CitadelSystem' && (
                      <div className="flex items-start gap-2 rounded-sm border bg-muted/50 p-3">
                        <Info className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                        <div className="min-w-0">
                          <div className="text-sm font-medium">Offline recovery</div>
                          <p className="text-xs text-muted-foreground">
                            The backup includes a PostgreSQL dump and keys managed in the data volume. The manifest
                            lists external settings by name only. Save external keys, including any custom Direct Agent
                            signing key, separately. Stop Citadel Core before restoring.
                          </p>
                        </div>
                      </div>
                    )}
                  </div>
                ),
              }),
              ...(currentSourceType === 'BindMount'
                ? [
                    defineField<BackupPolicyFormValue, 'source.platformId'>({
                      key: 'source.platformId',
                      label: 'Platform',
                      required: true,
                      disabled: isSourceLocked(resource),
                      description: 'Host whose filesystem contains the bind mount. Platform write access is required.',
                      render: (value, set) => (
                        <ResourceSelectorField
                          targetType={LookupResourceType.Platform}
                          selected={value}
                          disabled={disabled || isSourceLocked(resource)}
                          placeholder="Select Platform"
                          onSelect={(platform: PlatformView | undefined) =>
                            set({
                              source: {
                                $type: 'BindMount',
                                platformId: platform?.id ?? '',
                                hostPath: '',
                                dockerNodeId: null,
                              },
                            })
                          }
                        />
                      ),
                    }),
                    defineField<BackupPolicyFormValue, 'source.hostPath'>({
                      key: 'source.hostPath',
                      label: 'Host path',
                      required: true,
                      disabled: isSourceLocked(resource),
                      description:
                        'Existing absolute Linux host file or directory, for example /srv/app/data. Backups run live. Nested mounts, tmpfs and container layers are excluded.',
                      validate: (value) =>
                        String(value ?? '').startsWith('/') && String(value).length > 1
                          ? null
                          : 'Enter an absolute host path below the filesystem root.',
                      render: (value, set) => (
                        <FieldInput
                          value={value ?? ''}
                          disabled={disabled || isSourceLocked(resource)}
                          placeholder="/srv/app/data"
                          onChange={(hostPath) => set({ source: { hostPath } as any })}
                        />
                      ),
                    }),
                    ...(isSwarmSourcePlatform
                      ? [
                          defineField<BackupPolicyFormValue, 'source.dockerNodeId'>({
                            key: 'source.dockerNodeId',
                            label: 'Swarm Node',
                            required: true,
                            disabled: isSourceLocked(resource),
                            description:
                              'The path is backed up only on this Node. The policy does not follow rescheduled tasks.',
                            validate: (value) => (value ? null : 'Select the Node that owns this path.'),
                            render: (value, set) => {
                              const nodes = bindNodes.data?.data.items ?? [];
                              const selectedNode = nodes.find((node) => node.id === value);
                              return (
                                <ResourceSelectorField
                                  items={nodes
                                    .filter((node) => !node.isStale && node.status.toLowerCase() === 'ready')
                                    .map((node) => ({ id: node.id, name: node.hostname || node.id }))}
                                  selected={value ? { id: value, name: selectedNode?.hostname || value } : undefined}
                                  allowClear={false}
                                  disabled={disabled || isSourceLocked(resource) || bindNodes.isLoading}
                                  placeholder={bindNodes.isLoading ? 'Loading Nodes...' : 'Select a Node'}
                                  searchPlaceholder="Search Nodes..."
                                  onSelect={(node) => set({ source: { dockerNodeId: node?.id ?? null } as any })}
                                />
                              );
                            },
                          }),
                        ]
                      : []),
                  ]
                : []),
              ...(currentSourceType === 'DockerVolume'
                ? [
                    defineField<BackupPolicyFormValue, 'source.platformId'>({
                      key: 'source.platformId',
                      label: 'Platform',
                      required: true,
                      disabled: isSourceLocked(resource),
                      inlineDescription: true,
                      description: 'Platform that owns the Docker volume.',
                      render: (value, set) => (
                        <ResourceSelectorField
                          targetType={LookupResourceType.Platform}
                          selected={value}
                          disabled={disabled || isSourceLocked(resource)}
                          onSelect={(platform: PlatformView | undefined) =>
                            set((prev) => ({
                              source: {
                                ...(mergeSource(original.source, prev.source) as Extract<
                                  BackupSourceSpec,
                                  { $type: 'DockerVolume' }
                                >),
                                $type: 'DockerVolume',
                                platformId: platform?.id ?? '',
                                volumeName: '',
                                dockerNodeId: null,
                              },
                            }))
                          }
                          placeholder="Select Platform"
                        />
                      ),
                    }),
                    defineField<BackupPolicyFormValue, 'source.volumeName'>({
                      key: 'source.volumeName',
                      label: 'Volume',
                      required: true,
                      disabled: isSourceLocked(resource),
                      inlineDescription: true,
                      description: 'Docker volume name to back up.',
                      validate: (value) =>
                        currentSourceType === 'DockerVolume' && !String(value ?? '').trim()
                          ? 'Volume name is required'
                          : null,
                      render: (value, set) => (
                        <VolumeSelector
                          value={value ?? ''}
                          dockerNodeId={
                            (currentSource as Extract<BackupSourceSpec, { $type: 'DockerVolume' }>).dockerNodeId ?? null
                          }
                          volumes={volumeList.data?.data.volumes ?? []}
                          isLoading={volumeList.isLoading || volumeList.isFetching}
                          hasPlatform={Boolean(currentPlatformId)}
                          disabled={disabled || isSourceLocked(resource) || !currentPlatformId}
                          isSwarm={isSwarmSourcePlatform}
                          onChange={(volume) =>
                            set({
                              source: {
                                volumeName: volume?.name ?? '',
                                dockerNodeId: volume?.dockerNodeId ?? null,
                              } as any,
                            })
                          }
                        />
                      ),
                    }),
                    ...(!isSwarmSourcePlatform
                      ? [
                          defineField<BackupPolicyFormValue, 'source.consistency'>({
                            key: 'source.consistency',
                            label: 'Consistency',
                            required: true,
                            inlineDescription: true,
                            description: 'How Citadel handles containers that use the selected volume.',
                            render: (value, set) => (
                              <ItemSelector
                                value={value ?? VolumeBackupConsistency.Live}
                                collection={consistencyTypes}
                                disabled={disabled}
                                onChange={(consistency: VolumeBackupConsistency) =>
                                  set({ source: { consistency } as any })
                                }
                              />
                            ),
                          }),
                        ]
                      : []),
                  ]
                : []),
              ...(workload
                ? [
                    defineField<BackupPolicyFormValue>({
                      key: workload.key,
                      label: workload.label,
                      required: true,
                      disabled: isSourceLocked(resource),
                      description: workload.description,
                      validate: (value) => (!String(value ?? '').trim() ? workload.label + ' is required' : null),
                      render: (value, set) => (
                        <div className="flex max-w-150 flex-col gap-4">
                          <ResourceSelectorField
                            targetType={LookupResourceType[workload.kind]}
                            selected={value}
                            disabled={disabled || isSourceLocked(resource)}
                            onSelect={(selection: { id: string } | undefined) =>
                              set({ source: workload.create(selection?.id) })
                            }
                            placeholder={'Select ' + workload.label}
                          />
                          <WorkloadSourcePreview
                            kind={workload.kind}
                            preview={previewData}
                            isLoading={previewLoading}
                            hasSelection={Boolean(value)}
                          />
                        </div>
                      ),
                    }),
                  ]
                : []),
            ],
          }),
          defineGroupField<BackupPolicyFormValue>({
            id: 'destination',
            navigation: { icon: CitadelIcons.BackupRepository },
            label: 'Destination',
            items: [
              defineField<BackupPolicyFormValue, 'backupRepositoryId'>({
                key: 'backupRepositoryId',
                label: 'Repository',
                disabled: isSourceLocked(resource),
                required: true,
                inlineDescription: true,
                description: 'Backup repository where snapshots are stored.',
                validate: (value) => (!value ? 'Backup repository is required' : repositoryCompatibilityMessage),
                render: (value, set) => (
                  <div className="flex min-w-0 flex-col gap-2">
                    <ResourceSelectorField
                      targetType={LookupResourceType.BackupRepository}
                      selected={value}
                      disabled={disabled || isSourceLocked(resource)}
                      onSelect={(repository: { id: string } | undefined) =>
                        set({ backupRepositoryId: repository?.id ?? '' })
                      }
                      placeholder="Select Backup Repository"
                    />
                    {repositoryCompatibilityMessage && (
                      <div className="flex items-start gap-2 rounded-sm border border-status-warning-border bg-status-warning-subtle p-3 text-xs text-status-warning-foreground">
                        <TriangleAlert className="mt-0.5 size-3.5 shrink-0" />
                        <span>{repositoryCompatibilityMessage}</span>
                      </div>
                    )}
                  </div>
                ),
              }),
              defineField<BackupPolicyFormValue, 'keepLastSuccessful'>({
                key: 'keepLastSuccessful',
                label: 'Retention',
                required: true,
                inlineDescription: true,
                description: 'Successful runs to keep, including every snapshot in each run.',
                validate: (value) => {
                  const n = Number(value);
                  if (!Number.isInteger(n) || n < 1 || n > 1000) {
                    return 'Retention must be a whole number between 1 and 1,000 runs';
                  }
                  return null;
                },
                render: (value, set) => (
                  <FieldNumber
                    stepper
                    min={1}
                    max={1000}
                    step={1}
                    value={value ?? ''}
                    disabled={disabled}
                    onChange={(keepLastSuccessful) => set({ keepLastSuccessful })}
                  />
                ),
              }),
            ],
          }),
        ],
      }),
      Execution: executionSection({ disabled }),
      Schedule: scheduleSection({ id, disabled, automatedOperationsEnabled, currentScheduleEnabled }),
    }),
    [
      availableSourceTypes,
      workload,
      previewData,
      previewLoading,
      bindNodes.data?.data,
      bindNodes.isLoading,
      currentPlatformId,
      currentScheduleEnabled,
      currentSource,
      automatedOperationsEnabled,
      currentSourceType,
      disabled,
      id,
      mode,
      original.source,
      isSwarmSourcePlatform,
      repositoryCompatibilityMessage,
      resource,
      volumeList.data?.data,
      volumeList.isFetching,
      volumeList.isLoading,
    ],
  );

  return (
    <FormShell
      schema={schema}
      original={original}
      update={update}
      setUpdate={setUpdate}
      onSave={async (payload) => {
        await handleSave(payload);
        if (mode === 'add') refreshData();
      }}
      disabled={disabled}
      mode={mode}
      pending={isPending}
      draftKey={`backup-policy:${draftId}`}
      draftVersion={resource?.rowVersion ?? 1}
    />
  );
}

function VolumeSelector({
  value,
  dockerNodeId,
  volumes,
  isLoading,
  hasPlatform,
  disabled,
  isSwarm,
  onChange,
}: {
  value?: string;
  dockerNodeId?: string | null;
  volumes: VolumeView[];
  isLoading: boolean;
  hasPlatform: boolean;
  disabled?: boolean;
  isSwarm: boolean;
  onChange: (volume?: VolumeView) => void;
}) {
  const selectedId = volumeSelectorId(value ?? '', dockerNodeId);
  const options = useMemo(() => {
    const selectableVolumes = isSwarm
      ? volumes.filter(
          (volume) =>
            Boolean(volume.dockerNodeId) &&
            !volume.isStale &&
            volume.driver.toLowerCase() === 'local' &&
            !volume.clusterVolume &&
            Object.keys(volume.options ?? {}).length === 0,
        )
      : volumes;
    const items: VolumeSelectorItem[] = selectableVolumes.map((volume) => ({
      ...volume,
      id: volumeSelectorId(volume.name, volume.dockerNodeId),
      description: formatVolumeDescription(volume),
    }));

    if (value && !items.some((item) => item.id === selectedId)) {
      items.push({
        id: selectedId,
        name: value,
        dockerNodeId: dockerNodeId ?? null,
        description: 'Saved volume name',
      } as VolumeSelectorItem);
    }

    return items;
  }, [dockerNodeId, isSwarm, selectedId, value, volumes]);

  if (!hasPlatform) {
    return <div className="text-xs text-muted-foreground">Select a platform to load Docker volumes.</div>;
  }

  if (isLoading) {
    return (
      <div className="inline-flex items-center gap-2 text-xs text-muted-foreground">
        <LoaderCircle className="size-3.5 animate-spin" />
        Loading Docker volumes...
      </div>
    );
  }

  return (
    <div className="flex max-w-150 flex-col gap-2">
      {options.length > 0 || value ? (
        <ResourceSelectorField<VolumeSelectorItem>
          targetType={LookupResourceType.Volume}
          selected={selectedId}
          items={options}
          queryEnabled={false}
          allowClear={false}
          disabled={disabled}
          searchPlaceholder="Search volumes..."
          placeholder="Select a volume"
          onSelect={onChange}
          renderItem={(volume) => (
            <div className="flex min-w-0 flex-col">
              <span className="break-all font-medium leading-5">{volume.name}</span>
              <span className="text-xs text-muted-foreground">{volume.description}</span>
            </div>
          )}
        />
      ) : (
        <div className="rounded-sm border border-dashed bg-muted/20 p-3 text-xs text-muted-foreground">
          No Docker volumes were found on this platform.
        </div>
      )}
      <p className="text-xs text-muted-foreground">
        Select a Docker-managed volume, including an anonymous volume by its generated name. Bind mounts, tmpfs mounts,
        and the container writable layer are not covered by volume backups.
      </p>
    </div>
  );
}

type VolumeSelectorItem = {
  id: string;
  description: string;
} & VolumeView;

function volumeSelectorId(volumeName: string, dockerNodeId?: string | null) {
  return dockerNodeId ? `${dockerNodeId}:${volumeName}` : volumeName;
}

function formatVolumeDescription(volume: VolumeView) {
  return [
    volume.driver || 'local',
    volume.inUse ? 'In use' : 'Not in use',
    volume.backupCoverage?.status === BackupCoverageStatus.Protected ? 'Protected' : 'Not protected',
    volume.nodeHostname ?? volume.dockerNodeId,
    formatVolumeSize(volume.usageData?.size),
  ].join(' · ');
}

function formatVolumeSize(value: number | string | null | undefined) {
  if (value == null) return 'Size unavailable';

  const bytes = Number(value);
  return Number.isFinite(bytes) && bytes >= 0 ? byteTransform(bytes, 2) : 'Size unavailable';
}

function createSource(kind: BackupSourceSpec['$type']): BackupSourceSpec {
  switch (kind) {
    case 'CitadelSystem':
      return { $type: kind };
    case 'BindMount':
      return { $type: kind, platformId: '', hostPath: '', dockerNodeId: null };
    case 'DockerVolume':
      return { $type: kind, platformId: '', volumeName: '', consistency: VolumeBackupConsistency.Live };
    default:
      return workloadSources[kind].create();
  }
}

function isSourceLocked(resource?: BackupPolicyView) {
  return Boolean(resource?.firstSuccessfulRunAt);
}

function getRepositoryCompatibilityMessage(
  sourceType: BackupSourceSpec['$type'],
  repository?: BackupRepositoryView,
  sourcePlatform?: PlatformView,
  sourcePlatformId?: string,
) {
  if (!repository || repository.type !== BackupRepositoryType.FileSystem) return null;

  const spec = repository.spec as Extract<BackupRepositorySpec, { $type: 'FileSystem' }>;
  if (sourceType === 'CitadelSystem') {
    return spec.location === BackupExecutionLocation.Core
      ? null
      : 'Citadel backups can only use a Core filesystem repository or an S3-compatible repository.';
  }

  if (!sourcePlatformId || !sourcePlatform) return null;

  if (sourcePlatform.type === PlatformType.DockerSwarm) {
    return 'Docker Swarm Volume backups require an S3-compatible repository.';
  }

  if (spec.location === BackupExecutionLocation.Core && sourcePlatform.connectorType !== PlatformConnectorType.Local) {
    return 'Core filesystem repositories cannot back up Docker volumes on regular or edge agents. Use an S3-compatible repository or a filesystem repository on the same platform.';
  }

  if (spec.location === BackupExecutionLocation.Platform && spec.platformId !== sourcePlatform.id) {
    return `This filesystem repository belongs to another platform. Select a repository on ${sourcePlatform.name} or use an S3-compatible repository.`;
  }

  return null;
}

function toFormValue(resource?: BackupPolicyView): BackupPolicyFormValue {
  if (!resource) return emptyPolicy();

  return {
    id: resource.id,
    name: resource.name,
    description: resource.description ?? '',
    source: resource.source,
    backupRepositoryId: resource.backupRepositoryId,
    enabled: resource.enabled,
    scheduleEnabled: Boolean(resource.cron),
    cron: resource.cron ?? '',
    timeZone: resource.timeZone ?? 'UTC',
    webhook: resource.webhook ?? { enabled: false },
    keepLastSuccessful: resource.keepLastSuccessful,
    timeoutSeconds: resource.timeoutSeconds,
    alertOnFailure: resource.alertOnFailure,
    runAsActorId: resource.runAsActorId,
    tagIds: resource.tags?.map((tag) => tag.id) ?? [],
  };
}

function mergeSource(original: BackupSourceSpec, update?: BackupSourceSpec | null): BackupSourceSpec {
  if (!update) return original;
  if (update.$type && update.$type !== original.$type) return update;
  return { ...original, ...update } as BackupSourceSpec;
}

function toCreateInput(payload: BackupPolicyFormValue): BackupPolicyInput {
  return {
    name: payload.name,
    description: payload.description ?? null,
    source: normalizeSource(payload.source),
    backupRepositoryId: payload.backupRepositoryId,
    enabled: payload.enabled ?? true,
    cron: payload.scheduleEnabled ? payload.cron || null : null,
    timeZone: payload.scheduleEnabled ? payload.timeZone || 'UTC' : null,
    webhook: normalizeRunWebhook(payload.webhook),
    keepLastSuccessful: payload.keepLastSuccessful ?? 14,
    timeoutSeconds: payload.timeoutSeconds ?? 1800,
    alertOnFailure: payload.alertOnFailure ?? true,
    runAsActorId: payload.runAsActorId || null,
    tagIds: payload.tagIds ?? [],
  };
}

function toUpdateInput(
  payload: BackupPolicyFormValue,
  update: Partial<BackupPolicyFormValue>,
): UpdateBackupPolicyInput {
  const next: UpdateBackupPolicyInput = {};

  if ('description' in update) next.description = payload.description ?? null;
  if ('source' in update) next.source = normalizeSource(payload.source);
  if ('backupRepositoryId' in update) next.backupRepositoryId = payload.backupRepositoryId;
  if ('enabled' in update) next.enabled = payload.enabled ?? true;
  if ('keepLastSuccessful' in update) next.keepLastSuccessful = payload.keepLastSuccessful ?? 14;
  if ('timeoutSeconds' in update) next.timeoutSeconds = payload.timeoutSeconds ?? 1800;
  if ('alertOnFailure' in update) next.alertOnFailure = payload.alertOnFailure ?? true;
  if ('runAsActorId' in update) next.runAsActorId = payload.runAsActorId || null;
  if ('webhook' in update) next.webhook = normalizeRunWebhook(payload.webhook);

  if ('scheduleEnabled' in update || 'cron' in update || 'timeZone' in update) {
    next.cron = payload.scheduleEnabled ? payload.cron || null : null;
    next.timeZone = payload.scheduleEnabled ? payload.timeZone || 'UTC' : null;
  }

  return next;
}

function normalizeSource(source: BackupSourceSpec): BackupSourceSpec {
  if (source.$type === 'BindMount')
    return {
      $type: 'BindMount',
      platformId: source.platformId,
      hostPath: source.hostPath,
      dockerNodeId: source.dockerNodeId ?? null,
    };
  if (source.$type === 'DockerVolume') {
    return {
      $type: 'DockerVolume',
      platformId: source.platformId,
      volumeName: source.volumeName,
      consistency: source.consistency ?? VolumeBackupConsistency.Live,
      dockerNodeId: source.dockerNodeId ?? null,
    };
  }

  if (source.$type === 'Stack') return workloadSources.Stack.create(source.stackId);
  if (source.$type === 'Deployment') return workloadSources.Deployment.create(source.deploymentId);
  if (source.$type === 'SwarmService') return workloadSources.SwarmService.create(source.swarmServiceId);
  return createSource('CitadelSystem');
}
