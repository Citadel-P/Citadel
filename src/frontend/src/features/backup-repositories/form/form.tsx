import { bindingSourceIcon, CitadelIcons } from '@/lib/icons';
import { ClipboardList, Cloud, FolderLock } from 'lucide-react';
import { savedSecretOptions } from '@/lib/resource-binding-input';
import { statusTextClass } from '@/components/custom/status-tone';
import { useBackupRepositoryDraft } from '../hooks/useBackupRepositoryDraft';
import { storageProviderLabel, type S3Spec } from '../presets';
import { useS3Preset } from './provider';
import { type RepositorySecretTarget, useBackupRepositorySecrets } from '../hooks/useBackupRepositorySecrets';
import { useReconcileBackupRepository } from '../cache';
import {
  BackupRepositoryFormInput,
  createDefaultInput,
  createFileSystemSpec,
  createS3Spec,
  mergeSpec,
  toCreateInput,
  toUpdateInput,
} from '../input';
import {
  BackupRepositorySpec,
  BackupExecutionLocation,
  BackupRepositoryType,
  BackupRepositoryView,
  PlatformView,
  S3BucketLookup,
} from '@/api/generated/api.types';
import { ResourceSelectorField } from '@/components/custom/common';
import {
  FieldSegmentedControl,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldSwitch,
  FormShell,
  ItemSelector,
} from '@/components/custom/form-builder';
import { useMutate, useRead, useSaveResource } from '@/lib/hooks';
import { useMemo } from 'react';
import { useParams } from 'react-router';

export const repositoryTypes = {
  FileSystem: {
    label: 'Filesystem',
    description: 'Store repository data on Core or a connected Docker host.',
    icon: FolderLock,
  },
  S3Compatible: {
    label: 'S3-compatible',
    description: 'Store repository data in an S3-compatible object store.',
    icon: Cloud,
  },
} as const;

export const bucketLookupOptions = {
  Auto: {
    label: 'Auto',
    description: 'Use Restic default bucket lookup behavior.',
  },
  Path: {
    label: 'Path',
    description: 'Saved preference. Restic currently uses Auto.',
  },
  Dns: {
    label: 'DNS',
    description: 'Saved preference. Restic currently uses Auto.',
  },
} as const;

export const fileSystemLocationOptions = {
  Core: {
    label: 'Core filesystem',
    description: 'Store snapshots on the Citadel Core host or container volume.',
  },
  Platform: {
    label: 'Platform filesystem',
    description: 'Store snapshots on a Local, Agent, or Edge Agent Docker host.',
  },
} as const;

export function BackupRepositoryForm({
  mode,
  resource,
  disabled,
}: {
  mode: 'add' | 'edit';
  resource?: BackupRepositoryView;
  disabled?: boolean;
}) {
  const id = useParams().id;
  const { draft, setDraft, ready } = useBackupRepositoryDraft(resource);
  const reconcile = useReconcileBackupRepository();
  const { mutateAsync: createBackupRepository } = useMutate('createBackupRepository', { onSuccess: () => reconcile() });
  const { mutateAsync: updateBackupRepository } = useMutate('updateBackupRepository', {
    onSuccess: (_, { id }) => reconcile(id),
  });

  const { save: handleSave, isPending } = useSaveResource<BackupRepositoryFormInput, any>({
    mode,
    basePath: 'backup-repositories',
    entityName: 'Backup repository',
    onCreate: (payload) => createBackupRepository({ data: toCreateInput(payload) }),
    onUpdate: (payload) => updateBackupRepository({ id: id!, data: toUpdateInput(payload, resource!) } as any),
    onRefresh: () => {
      localStorage.removeItem(`backup-repository:${id ?? 'new'}`);
    },
  });

  const original = resource ?? createDefaultInput();
  const currentSpec = mergeSpec(original.spec, draft.spec);
  const selectedType = currentSpec?.$type ?? BackupRepositoryType.FileSystem;
  const fileSystemSpec = currentSpec as Extract<BackupRepositorySpec, { $type: 'FileSystem' }>;
  const selectedLocation = fileSystemSpec.location ?? BackupExecutionLocation.Core;
  const specDisabled = disabled || ready || isPending;

  const setup = useS3Preset(currentSpec.$type === 'S3Compatible' ? currentSpec : createS3Spec(), mode === 'add');

  const schema = useMemo(
    () => ({
      '': defineSection<BackupRepositoryFormInput>({
        title: '',
        items: [
          defineGroupField<BackupRepositoryFormInput>({
            id: 'details',
            navigation: { icon: ClipboardList },
            label: 'Details',
            items: [
              defineField<BackupRepositoryFormInput, 'name'>({
                key: 'name',
                label: 'Name',
                required: true,
                inlineDescription: true,
                description: 'Unique name for this repository.',
                render: (value, set) => (
                  <FieldInput
                    value={value ?? ''}
                    disabled={disabled}
                    placeholder="daily-core-backups"
                    onChange={(name) => set({ name })}
                  />
                ),
              }),
            ],
          }),
          defineGroupField<BackupRepositoryFormInput>({
            id: 'destination',
            navigation: { icon: CitadelIcons.BackupRepository },
            label: 'Destination',
            description: ready
              ? 'Ready repository destinations are locked. Create a new repository to change the destination.'
              : undefined,
            items: [
              defineField<BackupRepositoryFormInput, 'spec.$type'>({
                key: 'spec.$type',
                label: 'Type',
                required: true,
                disabled: specDisabled,
                render: (value, set) => (
                  <RepositoryTypeSelector
                    value={(value as BackupRepositoryType) ?? BackupRepositoryType.FileSystem}
                    disabled={specDisabled}
                    onChange={(nextType) => {
                      setup.reset();
                      set({
                        spec: nextType === BackupRepositoryType.S3Compatible ? createS3Spec() : createFileSystemSpec(),
                      });
                    }}
                  />
                ),
              }),
              ...(selectedType === BackupRepositoryType.FileSystem
                ? [
                    defineField<BackupRepositoryFormInput, 'spec.location'>({
                      key: 'spec.location',
                      label: 'Location',
                      required: true,
                      disabled: specDisabled,
                      inlineDescription: true,
                      description: 'Choose where this filesystem repository is physically stored.',
                      render: (value, set) => (
                        <ItemSelector
                          segmented
                          collection={fileSystemLocationOptions}
                          value={value ?? BackupExecutionLocation.Core}
                          disabled={specDisabled}
                          onChange={(location: BackupExecutionLocation) =>
                            set({
                              spec: {
                                location,
                                platformId:
                                  location === BackupExecutionLocation.Platform ? fileSystemSpec.platformId : null,
                              } as any,
                            })
                          }
                        />
                      ),
                    }),
                    ...(selectedLocation === BackupExecutionLocation.Platform
                      ? [
                          defineField<BackupRepositoryFormInput, 'spec.platformId'>({
                            key: 'spec.platformId',
                            label: 'Platform',
                            required: true,
                            disabled: specDisabled,
                            description:
                              'Snapshots stay on this Docker host. Swarm backups require an S3-compatible repository.',
                            validate: (value) =>
                              selectedLocation === BackupExecutionLocation.Platform && !value
                                ? 'Platform is required'
                                : null,
                            render: (value, set) => (
                              <FileSystemPlatformSelector
                                selected={value ?? undefined}
                                disabled={specDisabled}
                                onSelect={(platform: PlatformView | undefined) =>
                                  set({ spec: { platformId: platform?.id ?? null } as any })
                                }
                              />
                            ),
                          }),
                        ]
                      : []),
                    defineField<BackupRepositoryFormInput, 'spec.path'>({
                      key: 'spec.path',
                      label: 'Repository Path',
                      required: true,
                      disabled: specDisabled,
                      description:
                        selectedLocation === BackupExecutionLocation.Core
                          ? 'Core filesystem path. Relative paths are created under the configured Core backup repository root.'
                          : 'Existing absolute directory or Docker volume name on the selected host. Agent paths are not paths inside Core.',
                      render: (value, set) => (
                        <FieldInput
                          value={value ?? ''}
                          disabled={specDisabled}
                          placeholder={
                            selectedLocation === BackupExecutionLocation.Core
                              ? 'daily/core'
                              : '/srv/backups or backup-volume'
                          }
                          onChange={(path) => set({ spec: { path } as any })}
                        />
                      ),
                    }),
                  ]
                : []),
              defineField<BackupRepositoryFormInput, 'passwordSecretId'>({
                key: 'passwordSecretId',
                label: 'Password Secret',
                required: mode === 'add',
                disabled: mode === 'edit',
                inlineDescription: true,
                description: 'Stored secret used as the Restic repository password.',
                render: (value, set) => (
                  <SecretSelector
                    value={value ?? undefined}
                    disabled={disabled || mode === 'edit'}
                    repository={resource}
                    onChange={(passwordSecretId) => set({ passwordSecretId: passwordSecretId ?? '' })}
                  />
                ),
              }),
            ],
          }),
          ...(selectedType === BackupRepositoryType.S3Compatible
            ? [
                defineGroupField<BackupRepositoryFormInput>({
                  id: 's3',
                  navigation: { icon: Cloud },
                  label: 'S3',
                  items: [
                    defineField<BackupRepositoryFormInput, 'spec'>({
                      key: 'spec',
                      label: 'Storage provider',
                      description: mode === 'add' ? setup.preset.guidance : undefined,
                      disabled: mode === 'edit' || specDisabled,
                      render: (spec, set) =>
                        mode === 'edit' && spec?.$type === 'S3Compatible' ? (
                          <span className="text-sm">{storageProviderLabel(spec.endpoint)}</span>
                        ) : (
                          setup.selector((spec) => set({ spec }), specDisabled)
                        ),
                    }),
                    defineField<BackupRepositoryFormInput, 'spec.endpoint'>({
                      key: 'spec.endpoint',
                      label: 'Endpoint',
                      required: true,
                      disabled: specDisabled,
                      description: mode === 'edit' ? 'S3-compatible endpoint URL.' : setup.preset.description,
                      validate: () => setup.endpointError,
                      render: (value, set) => (
                        <FieldInput
                          value={value ?? ''}
                          disabled={specDisabled}
                          placeholder={setup.preset.example}
                          onChange={(endpoint) => set({ spec: setup.changeEndpoint(endpoint) as S3Spec })}
                        />
                      ),
                    }),
                    defineField<BackupRepositoryFormInput, 'spec.bucket'>({
                      key: 'spec.bucket',
                      label: 'Bucket',
                      required: true,
                      disabled: specDisabled,
                      render: (value, set) => (
                        <FieldInput
                          value={value ?? ''}
                          disabled={specDisabled}
                          placeholder="citadel-backups"
                          onChange={(bucket) => set({ spec: { bucket } as any })}
                        />
                      ),
                    }),
                    defineField<BackupRepositoryFormInput, 'spec.prefix'>({
                      key: 'spec.prefix',
                      label: 'Prefix',
                      required: false,
                      disabled: specDisabled,
                      render: (value, set) => (
                        <FieldInput
                          value={value ?? ''}
                          disabled={specDisabled}
                          placeholder="production/core"
                          onChange={(prefix) => set({ spec: { prefix: prefix || null } as any })}
                        />
                      ),
                    }),
                    defineField<BackupRepositoryFormInput, 'spec.region'>({
                      key: 'spec.region',

                      label: 'Region',
                      required: setup.regionRequired,
                      validate: () => setup.regionError,
                      description: setup.warning ? (
                        <span role="alert" className={statusTextClass.warning}>
                          {setup.warning}
                        </span>
                      ) : undefined,
                      disabled: specDisabled,
                      render: (value, set) => (
                        <FieldInput
                          value={value ?? ''}
                          disabled={specDisabled}
                          placeholder={setup.preset.region ?? 'us-east-1'}
                          onChange={(region) => set({ spec: setup.changeRegion(region) as S3Spec })}
                        />
                      ),
                    }),
                    ...(setup.showLookup
                      ? [
                          defineField<BackupRepositoryFormInput, 'spec.bucketLookup'>({
                            key: 'spec.bucketLookup',

                            label: 'Bucket Lookup',
                            required: true,
                            disabled: specDisabled,
                            render: (value, set) => (
                              <ItemSelector
                                collection={bucketLookupOptions}
                                disabled={specDisabled}
                                value={value ?? S3BucketLookup.Auto}
                                onChange={(bucketLookup: S3BucketLookup) => set({ spec: { bucketLookup } as any })}
                              />
                            ),
                          }),
                        ]
                      : []),
                    defineField<BackupRepositoryFormInput, 'spec.accessKeySecretId'>({
                      key: 'spec.accessKeySecretId',
                      label: 'Access Key Secret',
                      required: true,
                      disabled: specDisabled,
                      render: (value, set) => (
                        <SecretSelector
                          value={value}
                          disabled={specDisabled}
                          repository={resource}
                          onChange={(accessKeySecretId) => set({ spec: { accessKeySecretId } as any })}
                        />
                      ),
                    }),
                    defineField<BackupRepositoryFormInput, 'spec.secretKeySecretId'>({
                      key: 'spec.secretKeySecretId',
                      label: 'Secret Key Secret',
                      required: true,
                      disabled: specDisabled,
                      render: (value, set) => (
                        <SecretSelector
                          value={value}
                          disabled={specDisabled}
                          repository={resource}
                          onChange={(secretKeySecretId) => set({ spec: { secretKeySecretId } as any })}
                        />
                      ),
                    }),
                    defineField<BackupRepositoryFormInput, 'spec.sessionTokenSecretId'>({
                      key: 'spec.sessionTokenSecretId',
                      label: 'Session Token Secret',
                      required: false,
                      disabled: specDisabled,
                      render: (value, set) => (
                        <SecretSelector
                          value={value}
                          allowNone
                          disabled={specDisabled}
                          repository={resource}
                          onChange={(sessionTokenSecretId) => set({ spec: { sessionTokenSecretId } as any })}
                        />
                      ),
                    }),
                    ...(setup.showHttp
                      ? [
                          defineField<BackupRepositoryFormInput, 'spec.allowInsecureHttp'>({
                            key: 'spec.allowInsecureHttp',
                            label: 'Allow Insecure HTTP',
                            required: false,
                            disabled: specDisabled,
                            inlineDescription: true,
                            description: 'Allow plain HTTP endpoints for local object-store testing.',
                            render: (value, set) => (
                              <FieldSwitch
                                id="backup-repository-allow-insecure-http"
                                disabled={specDisabled}
                                checked={value ?? false}
                                onChange={(allowInsecureHttp) => set({ spec: { allowInsecureHttp } as any })}
                              />
                            ),
                          }),
                        ]
                      : []),
                  ],
                }),
              ]
            : []),
        ],
      }),
    }),
    [disabled, fileSystemSpec.platformId, mode, ready, resource, selectedLocation, selectedType, specDisabled, setup],
  );

  return (
    <FormShell
      mode={mode}
      schema={schema}
      original={original}
      update={draft}
      setUpdate={setDraft}
      onReset={() => {
        setup.reset();
        setDraft({});
      }}
      onSave={handleSave}
      pending={isPending}
      disabled={disabled}
      draftKey={`backup-repository:${id ?? 'new'}`}
      draftVersion={1}
    />
  );
}

const repositoryTypeOptions = Object.entries(repositoryTypes).map(([value, info]) => ({
  value: value as BackupRepositoryType,
  ...info,
}));

export function RepositoryTypeSelector({
  value,
  onChange,
  disabled,
}: {
  value: BackupRepositoryType;
  onChange: (value: BackupRepositoryType) => void;
  disabled?: boolean;
}) {
  return (
    <FieldSegmentedControl
      value={value}
      onChange={onChange}
      aria-label="Type"
      options={repositoryTypeOptions}
      placeholder="Select repository type"
      disabled={disabled}
    />
  );
}

export function FileSystemPlatformSelector({
  selected,
  disabled,
  onSelect,
}: {
  selected?: string;
  disabled?: boolean;
  onSelect: (platform: PlatformView | undefined) => void;
}) {
  const { data, isLoading } = useRead('listPlatforms');
  const platforms = data?.data.platforms ?? [];
  return (
    <ResourceSelectorField
      items={platforms.filter((platform) => platform.platformDescriptor?.$type === 'Docker')}
      selected={platforms.find((platform) => platform.id === selected) ?? selected}
      disabled={disabled || isLoading}
      onSelect={onSelect}
      placeholder={isLoading ? 'Loading platforms...' : 'Select Platform'}
      emptyMessage="No standalone Docker platforms available."
    />
  );
}

export function SecretSelector({
  value,
  onChange,
  disabled,
  allowNone = false,
  repository,
}: {
  value?: string | null;
  onChange: (value: string | null) => void;
  disabled?: boolean;
  allowNone?: boolean;
  repository?: RepositorySecretTarget | null;
}) {
  const { canList, secrets, isLoading } = useBackupRepositorySecrets(repository);
  if (!canList) {
    return <span className="text-sm text-muted-foreground">{value ? 'Configured' : 'None'}</span>;
  }

  const options = savedSecretOptions(secrets, 'Repository');
  return (
    <ResourceSelectorField
      items={options}
      getIcon={(item) => bindingSourceIcon(item.source)}
      selected={
        value
          ? (options.find((secret) => secret.id === value) ?? { id: value, name: value, source: 'Restricted' })
          : undefined
      }
      allowClear={allowNone}
      clearLabel="No session token"
      disabled={disabled || isLoading}
      placeholder={isLoading ? 'Loading secrets...' : allowNone ? 'No session token' : 'Select a stored secret'}
      searchPlaceholder="Search secrets..."
      emptyMessage={
        secrets.length === 0 ? 'No stored secrets found. Create one from Bindings first.' : 'No results found.'
      }
      onSelect={(secret) => onChange(secret?.id ?? null)}
    />
  );
}
