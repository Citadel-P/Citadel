import { CitadelIcons } from '@/lib/icons';
import { GitBranch } from 'lucide-react';
import { buildOptionsSection } from './build-options';
import { resourceDetails } from '@/components/custom/resource-details';
import { useReconcileBuildProject } from '../cache';
import {
  GitRepositoryBranchResponse,
  GitRepositoryRefView,
  BuildProjectInput,
  AuthorizedProject,
  AuthorizedPool,
  BuildProjectBuilderKind,
  LookupResourceType,
  LicenseCapability,
  PlatformConnectorType,
  ResourceType,
  UpdateBuildProjectInput,
} from '@/api/generated/api.types';
import { ResourceSelectorField } from '@/components/custom/common';
import { normalizeRunWebhook, runWebhookGroup } from '@/components/custom/run-webhook';
import {
  FieldInput,
  FieldSelect,
  FieldSwitch,
  FormShell,
  defineField,
  defineGroupField,
  defineSection,
} from '@/components/custom/form-builder';
import { Constants } from '@/lib/constants';
import { useMutate, useRead, useSaveResource } from '@/lib/hooks';
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useParams, useSearchParams } from 'react-router';
import { useConfigurationCopyReview } from '@/components/custom/use-configuration-copy-review';
import { AlertMessage } from '@/components/custom/alert-message';
import { useBuildRunQuery } from '../hooks/useBuildRunQuery';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';

export type BuildInput = BuildProjectInput | UpdateBuildProjectInput;

const defaultBuild: BuildProjectInput = {
  name: '',
  description: null,
  enabled: true,
  gitRepositoryId: '',
  branch: 'main',
  contextPath: '.',
  dockerfilePath: 'Dockerfile',
  target: null,
  buildArgs: [],
  buildSecrets: [],
  builderKind: BuildProjectBuilderKind.Platform,
  platformId: '',
  buildAgentPoolId: null,
  pushToRegistry: true,
  registryId: null,
  imageRepository: '',
  tagTemplates: ['{branch}-{shortSha}'],
  webhook: { enabled: false },
  timeoutSeconds: 1800,
  retentionRunCount: 20,
  tagIds: [],
};

const shortSha = (value?: string | null) => (value ? value.slice(0, 12) : '-');
const agentContextLimitLabel = '16 MB';
type GitBranchOption = {
  branch: string;
  commitSha?: string | null;
  lastError?: string | null;
};

const GitBranchField = ({
  repoId,
  value,
  branches,
  isFetching,
  discoveryFailed,
  onChange,
}: {
  repoId?: string | null;
  value?: string | null;
  branches: GitBranchOption[];
  isFetching?: boolean;
  discoveryFailed?: boolean;
  onChange: (branch: string) => void;
}) => {
  const options = useMemo(() => {
    return branches.map((option) => ({
      value: option.branch,
      label: (
        <span className="flex min-w-0 items-center gap-2">
          <GitBranch className="size-3.5 text-muted-foreground" />
          <span className="truncate">{option.branch}</span>
          {option?.commitSha ? (
            <span className="font-mono text-xs text-muted-foreground">{shortSha(option.commitSha)}</span>
          ) : null}
        </span>
      ),
    }));
  }, [branches]);

  if (!repoId || options.length === 0) {
    return (
      <div className="flex flex-col gap-2">
        <FieldInput value={value ?? ''} onChange={onChange} placeholder="main" />
        <p className="text-xs text-muted-foreground">
          {isFetching
            ? 'Discovering branches from the selected repository.'
            : discoveryFailed
              ? 'Could not discover remote branches. Check repository access, or type a branch manually.'
              : 'Select a repository to discover branches. You can still type a branch manually.'}
        </p>
      </div>
    );
  }

  const selectedBranch = branches.find((branch) => branch.branch === value);
  const hasSelectedBranch = Boolean(selectedBranch);

  return (
    <div className="flex flex-col gap-2">
      <FieldSelect
        value={hasSelectedBranch ? (value ?? undefined) : undefined}
        onChange={onChange}
        options={options}
        placeholder="Select branch"
      />
      {value && !hasSelectedBranch ? (
        <p className="text-xs text-destructive">Branch &quot;{value}&quot; was not found in the selected repository.</p>
      ) : null}
      {discoveryFailed ? (
        <p className="text-xs text-muted-foreground">Could not refresh remote branches; showing synced refs.</p>
      ) : null}
      {selectedBranch?.lastError ? <p className="text-xs text-destructive">{selectedBranch.lastError}</p> : null}
    </div>
  );
};

const BuildPlatformField = ({
  value,
  options,
  hasLoaded,
  isLoading,
  selectedConnectorType,
  disabled,
  onChange,
}: {
  value?: string | null;
  options: Array<{ value: string; label: ReactNode }>;
  hasLoaded: boolean;
  isLoading?: boolean;
  selectedConnectorType?: PlatformConnectorType;
  disabled?: boolean;
  onChange: (platformId: string) => void;
}) => {
  const isSupportedSelection = options.some((option) => option.value === value);
  const hasUnsupportedSelection = hasLoaded && Boolean(value) && !isSupportedSelection;
  const message = hasUnsupportedSelection
    ? `This build uses a ${formatConnectorType(selectedConnectorType)} platform that is no longer available. Select another platform before saving.`
    : options.length === 0 && hasLoaded
      ? 'No Docker platforms are available. Add a platform before creating a build.'
      : isAgentConnector(selectedConnectorType)
        ? `Agent builds package the selected context and transfer it to the agent. Keep it below ${agentContextLimitLabel} after .dockerignore filtering.`
        : 'Select the Docker platform that runs this build. Local, agent, and edge-agent connectors are supported.';

  return (
    <div className="flex flex-col gap-2">
      <FieldSelect
        value={isSupportedSelection ? (value ?? undefined) : undefined}
        onChange={onChange}
        options={options}
        disabled={disabled || isLoading || options.length === 0}
        placeholder={isLoading ? 'Loading platforms...' : 'Select platform'}
      />
      <p className={hasUnsupportedSelection ? 'text-xs text-destructive' : 'text-xs text-muted-foreground'}>
        {message}
      </p>
    </div>
  );
};

const BuildPoolField = ({
  value,
  pools,
  isLoading,
  disabled,
  onChange,
}: {
  value?: string | null;
  pools: AuthorizedPool[];
  isLoading?: boolean;
  disabled?: boolean;
  onChange: (poolId: string) => void;
}) => {
  const enabledPools = pools.filter((pool) => pool.enabled);
  const selected = pools.find((pool) => pool.id === value);
  const options = enabledPools.map((pool) => ({
    value: pool.id,
    label: (
      <span className="flex min-w-0 flex-col">
        <span className="truncate">{pool.name}</span>
        <span className="truncate text-xs text-muted-foreground">{pool.provider}</span>
      </span>
    ),
  }));
  const hasValidSelection = options.some((option) => option.value === value);
  const hasArchivedSelection = Boolean(value) && !hasValidSelection && Boolean(selected);

  return (
    <div className="flex flex-col gap-2">
      <FieldSelect
        value={hasValidSelection ? (value ?? undefined) : undefined}
        options={options}
        disabled={disabled || isLoading || options.length === 0}
        placeholder={isLoading ? 'Loading build pools...' : 'Select build pool'}
        onChange={onChange}
      />
      <p className={hasArchivedSelection ? 'text-xs text-destructive' : 'text-xs text-muted-foreground'}>
        {hasArchivedSelection
          ? 'This build pool is no longer enabled. Select another pool before saving.'
          : options.length === 0 && !isLoading
            ? 'No enabled build pools are available. Add a Build Pool before selecting this runner.'
            : 'External builder pool that will run this build when the pool runtime is enabled.'}
      </p>
    </div>
  );
};

function formatConnectorType(connectorType?: PlatformConnectorType) {
  switch (connectorType) {
    case PlatformConnectorType.Agent:
      return 'agent';
    case PlatformConnectorType.EdgeAgent:
      return 'edge-agent';
    case PlatformConnectorType.Local:
      return 'local';
    default:
      return 'unsupported';
  }
}

function isAgentConnector(connectorType?: PlatformConnectorType) {
  return connectorType === PlatformConnectorType.Agent || connectorType === PlatformConnectorType.EdgeAgent;
}

export const BuildForm = ({
  mode,
  resource,
  disabled,
  metadataChanged,
}: {
  mode: 'add' | 'edit';
  resource?: AuthorizedProject;
  disabled?: boolean;
  metadataChanged?: boolean;
}) => {
  const id = useParams().id;
  const [searchParams] = useSearchParams();
  const duplicateFrom = mode === 'add' ? searchParams.get('duplicateFrom') : null;
  const loadedDuplicate = useRef<string | null>(null);
  const { data: duplicateData, isFetching: duplicateLoading } = useRead(
    'getBuildProjectDuplicateDraft',
    { id: duplicateFrom ?? '' },
    { enabled: !!duplicateFrom },
  );
  const duplicate = duplicateData?.data;
  const [update, setUpdate] = useState<Partial<BuildInput>>({});
  useEffect(() => {
    if (!duplicateFrom || !duplicate || loadedDuplicate.current === duplicateFrom) return;
    loadedDuplicate.current = duplicateFrom;
    setUpdate(duplicate.draft);
  }, [duplicateFrom, duplicate]);
  const copyReview = useConfigurationCopyReview<BuildInput>({
    title: 'Review build project copy',
    sourceName: duplicate?.sourceName ?? '',
    describe: (payload) => ({
      name: 'name' in payload ? payload.name : '',
      activation: 'The project starts disabled with its webhook off.',
      warning:
        'The copy shares Git, registry, build target and secret references. Check the image name and tag templates to avoid overwriting existing tags.',
      details: (
        <p>
          Output{' '}
          <strong>
            {payload.pushToRegistry === false
              ? 'Local image only'
              : payload.imageRepository || 'No image repository selected'}
          </strong>
        </p>
      ),
      exclusions: 'Excludes build history, artifacts, access grants and webhook credentials.',
    }),
  });
  const { runId: urlRunId, hash: urlHash, clearRunId } = useBuildRunQuery();
  const { hasCapability: hasLicenseCapability } = useLicenseEntitlements();
  const automatedOperationsEnabled = hasLicenseCapability(LicenseCapability.AutomatedOperations);
  const elasticBuildExecutionEnabled = hasLicenseCapability(LicenseCapability.ElasticBuildExecution);
  const reconcile = useReconcileBuildProject();
  const createBuild = useMutate('createBuildProject', { onSuccess: () => reconcile() });
  const updateBuild = useMutate('updateBuildProject', { onSuccess: (_, { id }) => reconcile(id) });
  const currentGitRepositoryId = update.gitRepositoryId ?? resource?.gitRepositoryId ?? defaultBuild.gitRepositoryId;
  const { data: gitRefsData, isFetching: isFetchingGitRefs } = useRead(
    'getGitRepositoryRefs',
    { id: currentGitRepositoryId ?? '' },
    { enabled: !!currentGitRepositoryId },
  );
  const {
    data: gitBranchesData,
    isFetching: isFetchingGitBranches,
    isError: isGitBranchesError,
  } = useRead(
    'discoverGitRepositoryBranches',
    { id: currentGitRepositoryId ?? '' },
    { enabled: !!currentGitRepositoryId },
  );
  const { data: platformsData, isLoading: isLoadingPlatforms } = useRead('listPlatforms');
  const { data: buildPoolsData, isLoading: isLoadingBuildPools } = useRead('listBuildAgentPools');
  const { data: secretsData, isLoading: isLoadingSecrets } = useRead(
    'listSecretDefinitions',
    {
      query: {
        targetResourceType: ResourceType.Build,
        targetResourceId: id,
      },
    },
    { enabled: !disabled },
  );
  const gitRefs = useMemo(() => gitRefsData?.data.refs ?? [], [gitRefsData?.data.refs]);
  const gitBranches = useMemo(
    () => mapBranchOptions(gitBranchesData?.data.branches ?? [], gitRefs),
    [gitBranchesData?.data.branches, gitRefs],
  );
  const platforms = useMemo(() => platformsData?.data.platforms ?? [], [platformsData?.data.platforms]);
  const buildPools = useMemo(() => buildPoolsData?.data.pools ?? [], [buildPoolsData?.data.pools]);
  const secrets = useMemo(() => secretsData?.data.secrets ?? [], [secretsData?.data.secrets]);
  const pushToRegistry = update.pushToRegistry ?? resource?.pushToRegistry ?? true;
  const currentBuilderKind = update.builderKind ?? resource?.builderKind ?? defaultBuild.builderKind;
  const currentPlatformId = update.platformId ?? resource?.platformId ?? defaultBuild.platformId;
  const fallbackPlatformId = currentPlatformId || resource?.platformId || platforms[0]?.id || '';
  const selectedPlatform = useMemo(
    () => platforms.find((platform) => platform.id === currentPlatformId),
    [currentPlatformId, platforms],
  );
  const platformOptions = useMemo(
    () =>
      platforms.map((platform) => ({
        value: platform.id,
        label: (
          <span className="flex min-w-0 items-center gap-2">
            <span className="truncate">{platform.name}</span>
            <span className="text-xs text-muted-foreground">{formatConnectorType(platform.connectorType)}</span>
          </span>
        ),
      })),
    [platforms],
  );

  const { save: handleSave, isPending } = useSaveResource<BuildInput, any>({
    mode,
    basePath: 'builds',
    entityName: 'Build',
    onCreate: (payload) => createBuild.mutateAsync({ data: normalizePayload(payload, mode) as BuildProjectInput }),
    onUpdate: (payload) =>
      updateBuild.mutateAsync({ id: id!, data: normalizePayload(payload, mode) as UpdateBuildProjectInput }),
    onRefresh: () => {
      localStorage.removeItem(`Build:${id ?? 'new'}`);
    },
    extractName: (payload, response) =>
      response?.data?.name ?? ('name' in payload ? payload.name : undefined) ?? resource?.name ?? 'Build',
  });
  const handleConfigSave = useCallback(
    async (payload: BuildInput) => {
      if (urlRunId || urlHash === '#runs') {
        clearRunId({ hash: urlHash === '#runs' ? '#config' : undefined });
      }

      await handleSave(payload);
    },
    [clearRunId, handleSave, urlHash, urlRunId],
  );

  const original = useMemo<BuildInput>(() => {
    if (!resource) return defaultBuild;

    return {
      description: resource.description,
      enabled: resource.enabled,
      gitRepositoryId: resource.gitRepositoryId,
      branch: resource.branch,
      contextPath: resource.contextPath,
      dockerfilePath: resource.dockerfilePath,
      target: resource.target,
      buildArgs: resource.buildArgs,
      buildSecrets: resource.buildSecrets,
      platformId: resource.platformId,
      builderKind: resource.builderKind ?? BuildProjectBuilderKind.Platform,
      buildAgentPoolId: resource.buildAgentPoolId ?? null,
      pushToRegistry: resource.pushToRegistry,
      registryId: resource.registryId,
      imageRepository: resource.imageRepository,
      tagTemplates: resource.tagTemplates,
      webhook: resource.webhook ?? { enabled: false },
      timeoutSeconds: resource.timeoutSeconds,
      retentionRunCount: resource.retentionRunCount,
    };
  }, [resource]);

  const schema = useMemo(
    () => ({
      Source: defineSection<BuildInput>({
        title: '',
        items: [
          ...(mode === 'add'
            ? [
                resourceDetails({
                  nameHint: 'Internal identifier for this workload.',
                  namePlaceholder: 'api-image',
                  descriptionHint: 'Optional description of this workload.',
                  tagsHint: 'Optional tags for filtering and grouping build projects.',
                  validateName: (v) =>
                    !new RegExp(Constants.validNameIdentifier).test(v ?? '') ? 'Invalid name format' : null,
                }),
              ]
            : []),
          defineGroupField<BuildInput>({
            id: 'source',
            navigation: { icon: CitadelIcons.GitRepository },
            label: 'Git Source',
            items: [
              defineField({
                key: 'gitRepositoryId',
                label: 'Git Repository',
                description: 'Git repository that contains the Docker build context and Dockerfile.',
                required: true,
                render: (value, set) => (
                  <ResourceSelectorField
                    targetType={LookupResourceType.GitRepository}
                    selected={value}
                    onSelect={(item) => set({ gitRepositoryId: item?.id ?? '' })}
                    placeholder="Select Git Repository"
                  />
                ),
              }),
              defineField({
                key: 'branch',
                label: 'Branch',
                description:
                  'Branch Citadel checks out before building. Branches are discovered from the selected repository.',
                required: true,
                validate: (value) =>
                  gitBranches.length > 0 && !gitBranches.some((branch) => branch.branch === value)
                    ? 'Select a valid repository branch.'
                    : null,
                render: (value, set) => (
                  <GitBranchField
                    repoId={currentGitRepositoryId}
                    value={value ?? ''}
                    branches={gitBranches}
                    isFetching={isFetchingGitBranches || isFetchingGitRefs}
                    discoveryFailed={isGitBranchesError}
                    onChange={(branch) => set({ branch })}
                  />
                ),
              }),
              defineField({
                key: 'contextPath',
                label: 'Context',
                description: 'Directory, relative to the repository root, sent to Docker as the build context.',
                required: true,
                validate: validateRepoRelativePath,
                render: (value, set) => (
                  <div className="flex flex-col gap-2">
                    <FieldInput value={value ?? ''} onChange={(v) => set({ contextPath: v })} placeholder="." />
                    <p className="text-xs text-muted-foreground">
                      {isAgentConnector(selectedPlatform?.connectorType)
                        ? `Agent and edge-agent builds upload this directory to the runner. Use .dockerignore to keep the transferred context under ${agentContextLimitLabel}.`
                        : 'Docker receives this directory as the build context. Use .dockerignore to keep builds fast.'}
                    </p>
                  </div>
                ),
              }),
              defineField({
                key: 'dockerfilePath',
                label: 'Dockerfile',
                description:
                  'Dockerfile path. Use a repository-relative path, or use Dockerfile when it is inside the selected context.',
                required: true,
                validate: validateRepoRelativePath,
                render: (value, set) => (
                  <FieldInput
                    value={value ?? ''}
                    onChange={(v) => set({ dockerfilePath: v })}
                    placeholder="Dockerfile"
                  />
                ),
              }),
              defineField({
                key: 'target',
                label: 'Target stage',
                description:
                  'Optional multi-stage Dockerfile target to build. Leave blank to build the default final stage.',
                render: (value, set) => <FieldInput value={value ?? ''} onChange={(v) => set({ target: v || null })} />,
              }),
            ],
          }),
        ],
      }),
      Output: defineSection<BuildInput>({
        title: 'Output',
        items: [
          defineGroupField<BuildInput>({
            id: 'runner',
            navigation: { icon: CitadelIcons.Build },
            label: 'Runner and image output',
            items: [
              defineField({
                key: 'builderKind',
                label: 'Builder',
                description: 'Choose where Docker builds are executed.',
                required: true,
                render: (value, set) => (
                  <FieldSelect
                    value={value ?? BuildProjectBuilderKind.Platform}
                    disabled={disabled}
                    onChange={(builderKind) =>
                      set({
                        builderKind: builderKind as BuildProjectBuilderKind,
                        platformId: builderKind === BuildProjectBuilderKind.Platform ? fallbackPlatformId : null,
                        buildAgentPoolId:
                          builderKind === BuildProjectBuilderKind.BuildAgentPool
                            ? (update.buildAgentPoolId ?? resource?.buildAgentPoolId ?? null)
                            : null,
                      } as any)
                    }
                    options={[
                      { value: BuildProjectBuilderKind.Platform, label: 'Docker platform' },
                      {
                        value: BuildProjectBuilderKind.BuildAgentPool,
                        label: 'Build pool',
                        disabled: !elasticBuildExecutionEnabled,
                        requiredLicense: !elasticBuildExecutionEnabled ? ('Team' as const) : undefined,
                      },
                    ]}
                  />
                ),
              }),
              ...(currentBuilderKind === BuildProjectBuilderKind.BuildAgentPool
                ? [
                    defineField<BuildInput, 'buildAgentPoolId'>({
                      key: 'buildAgentPoolId',
                      label: 'Build pool',
                      disabled: !elasticBuildExecutionEnabled,
                      description: 'External builder pool that will run this build.',
                      required: true,
                      validate: (value) =>
                        value && buildPools.some((pool) => pool.enabled && pool.id === value)
                          ? null
                          : 'Select an enabled build pool.',
                      render: (value, set) => (
                        <BuildPoolField
                          value={value}
                          pools={buildPools}
                          isLoading={isLoadingBuildPools}
                          disabled={disabled || !elasticBuildExecutionEnabled}
                          onChange={(buildAgentPoolId) => set({ buildAgentPoolId })}
                        />
                      ),
                    }),
                  ]
                : [
                    defineField<BuildInput, 'platformId'>({
                      key: 'platformId',
                      label: 'Platform',
                      description:
                        'Docker platform that runs the build. Local, agent, and edge-agent connectors are supported.',
                      required: true,
                      validate: (value) =>
                        platformsData && value && !platforms.some((platform) => platform.id === value)
                          ? 'Select an available Docker platform.'
                          : null,
                      render: (value, set) => (
                        <BuildPlatformField
                          value={value}
                          options={platformOptions}
                          hasLoaded={Boolean(platformsData)}
                          isLoading={isLoadingPlatforms}
                          selectedConnectorType={platforms.find((platform) => platform.id === value)?.connectorType}
                          disabled={disabled}
                          onChange={(platformId) => set({ platformId })}
                        />
                      ),
                    }),
                  ]),
              defineField({
                key: 'pushToRegistry',
                label: 'Push to registry',
                description: pushToRegistry
                  ? 'Push the built image to the selected registry.'
                  : 'The image is tagged locally on the selected builder. Other platforms cannot access it automatically, and ephemeral builders may remove it during cleanup.',
                render: (value, set) => (
                  <FieldSwitch
                    id="build-push-to-registry"
                    checked={value ?? true}
                    disabled={disabled}
                    onChange={(pushToRegistry) => set({ pushToRegistry })}
                  />
                ),
              }),
              ...(pushToRegistry
                ? [
                    defineField<BuildInput, 'registryId'>({
                      key: 'registryId',
                      label: 'Container Registry',
                      description: 'Where Citadel pushes the generated image tags.',
                      required: true,
                      render: (value, set) => (
                        <ResourceSelectorField
                          targetType={LookupResourceType.Registry}
                          selected={value}
                          onSelect={(item) => set({ registryId: item?.id ?? null })}
                          placeholder="Select Container Registry"
                        />
                      ),
                    }),
                    defineField<BuildInput, 'imageRepository'>({
                      key: 'imageRepository',
                      label: 'Image repository',
                      description: 'Repository name under the selected registry, for example team/api.',
                      required: true,
                      render: (value, set) => (
                        <FieldInput
                          value={value ?? ''}
                          onChange={(v) => set({ imageRepository: v })}
                          placeholder="team/api"
                        />
                      ),
                    }),
                  ]
                : []),
              defineField({
                key: 'tagTemplates',
                label: 'Tags',
                required: true,
                description: 'Comma-separated tag templates. Supported tokens include {branch}, {shortSha}, and {sha}.',
                render: (value, set) => (
                  <FieldInput
                    value={(value ?? []).join(', ')}
                    onChange={(v) =>
                      set({
                        tagTemplates: String(v)
                          .split(',')
                          .map((item) => item.trim())
                          .filter(Boolean),
                      })
                    }
                    placeholder="{branch}-{shortSha}, latest"
                  />
                ),
              }),
            ],
          }),
          runWebhookGroup({
            resourceType: 'build',
            resourceId: id,
            description: 'Allow a Git provider webhook to queue this build when matching source files change.',
            automatedOperationsEnabled,
            disabled,
            duplicating: !!duplicateFrom,
            defaultBranch: update.branch ?? original.branch,
          }),
        ],
      }),
      Build: buildOptionsSection({ disabled, duplicateFrom, secrets, isLoadingSecrets }),
    }),
    [
      currentGitRepositoryId,
      currentBuilderKind,
      pushToRegistry,
      automatedOperationsEnabled,
      elasticBuildExecutionEnabled,
      fallbackPlatformId,
      disabled,
      buildPools,
      gitBranches,
      id,
      isLoadingBuildPools,
      isFetchingGitBranches,
      isFetchingGitRefs,
      isGitBranchesError,
      isLoadingPlatforms,
      isLoadingSecrets,
      mode,
      original.branch,
      platformOptions,
      platforms,
      platformsData,
      secrets,
      selectedPlatform?.connectorType,
      resource?.buildAgentPoolId,
      duplicateFrom,
      update.branch,
      update.buildAgentPoolId,
    ],
  );

  return (
    <>
      {duplicateFrom && (
        <AlertMessage type="info" title="Configuration copy">
          Review the copied configuration. The project is created disabled, with no webhook. No build will run.
        </AlertMessage>
      )}
      <FormShell<BuildInput>
        key={`${resource?.id ?? 'new'}:${metadataChanged ? 'metadata' : 'base'}`}
        title=""
        schema={schema}
        original={original}
        update={update}
        setUpdate={setUpdate}
        onSave={handleConfigSave}
        disabled={disabled}
        pending={isPending}
        mode={mode}
        saveDisabled={!!duplicateFrom && (duplicateLoading || !duplicate)}
        saveLabel={duplicateFrom ? 'Review & create' : undefined}
        confirmSave={duplicateFrom ? copyReview.confirmSave : undefined}
        draftKey={duplicateFrom ? undefined : `Build:${id ?? 'new'}`}
        draftVersion={resource?.rowVersion ?? 'new'}
      />
      {copyReview.review}
    </>
  );
};

function normalizePayload(payload: BuildInput, mode: 'add' | 'edit') {
  const builderKind = payload.builderKind ?? BuildProjectBuilderKind.Platform;
  const normalized = {
    ...payload,
    description: payload.description ?? null,
    builderKind,
    pushToRegistry: payload.pushToRegistry ?? true,
    registryId: payload.pushToRegistry === false ? null : payload.registryId,
    imageRepository: payload.pushToRegistry === false ? '' : payload.imageRepository,
    platformId: builderKind === BuildProjectBuilderKind.Platform ? payload.platformId : null,
    buildAgentPoolId: builderKind === BuildProjectBuilderKind.BuildAgentPool ? payload.buildAgentPoolId : null,
    branch: payload.branch || 'main',
    contextPath: payload.contextPath || '.',
    dockerfilePath: payload.dockerfilePath || 'Dockerfile',
    target: payload.target || null,
    buildArgs: payload.buildArgs ?? [],
    buildSecrets:
      payload.buildSecrets
        ?.map((secret) => ({
          id: secret.id.trim(),
          secretId: secret.secretId,
        }))
        .filter((secret) => secret.id || secret.secretId) ?? [],
    tagTemplates: payload.tagTemplates?.filter(Boolean) ?? ['{branch}-{shortSha}'],
    webhook:
      'duplicateSourceId' in payload && payload.duplicateSourceId
        ? null
        : payload.webhook?.enabled === true
          ? normalizeRunWebhook(payload.webhook)
          : { enabled: false },
    timeoutSeconds: Number(payload.timeoutSeconds ?? 1800),
    retentionRunCount: Number(payload.retentionRunCount ?? 20),
  };

  if (mode === 'edit') {
    delete (normalized as Partial<BuildProjectInput>).name;
    delete (normalized as Partial<BuildProjectInput>).tagIds;
  }

  return normalized;
}

function mapBranchOptions(
  discoveredBranches: GitRepositoryBranchResponse[],
  syncedRefs: GitRepositoryRefView[],
): GitBranchOption[] {
  if (discoveredBranches.length > 0) {
    return discoveredBranches.map((branch) => ({
      branch: branch.branch,
      commitSha: branch.commitSha,
    }));
  }

  return syncedRefs.map((ref) => ({
    branch: ref.branch,
    commitSha: ref.resolvedCommitSha,
    lastError: ref.lastError,
  }));
}

function validateRepoRelativePath(value: unknown) {
  const path = String(value ?? '').trim();
  if (!path) return 'Path is required.';
  if (path.includes('\0')) return 'Path is invalid.';
  if (/^[a-zA-Z]:[\\/]/.test(path) || path.startsWith('/') || path.startsWith('\\')) {
    return 'Use a path relative to the repository root.';
  }

  const segments = path.replace(/\\/g, '/').split('/');
  if (segments.some((segment) => segment === '..')) return 'Path cannot leave the repository.';
  return null;
}
