import { useHostSelection, type LinkReview } from './host-selection';
import { CitadelIcons } from '@/lib/icons';
import { Files, FolderGit2, FolderInput, KeyRound, Loader2 } from 'lucide-react';
import {
  normalizeGitPath,
  shortSha,
  validateGitPathList,
  validateGitPathItem,
  validateCommitSha,
  duplicatePathMessage,
  validateDiscoveredPathList,
  validateGitDiscoveredPathItem,
  GitBranchField,
  GitSourceStateHint,
  GitDiscoveredPathsField,
} from './git-source-fields';
import { deploymentFields } from './deployment-fields';
import { getDeployedStackCommit } from '../update-status';
import { composeSettings, imageAndUpdateFields, projectNameField, workingDirectoryField } from './compose-fields';
import { resourceDetails } from '@/components/custom/resource-details';
import { sameWorkloadFiles, useWorkloadDraft } from '@/lib/use-workload-draft';
import { fileForSave } from '@/lib/file-bindings';
import { StackFiles } from '@/components/custom/workload-files';
import type { StackFileView } from '@/api/generated/api.types';
import standaloneStarter from './standalone-starter.yaml?raw';
import swarmStarter from './swarm-starter.yaml?raw';
import { useConfigurationCopyReview } from '@/components/custom/use-configuration-copy-review';
import { draftFile, useFileDraft, withoutDraftId } from './file-draft';
import { useFormDraftKey } from '@/lib/form-drafts';
import {
  PlatformView,
  StackConfigView,
  CreateStackInput,
  PatchStackInput,
  LookupResourceType,
  StackUpdateBehavior,
  StackSource,
  StackDriftMode,
  GitRepositoryRefView,
  GitComposeProjectCandidate,
  LicenseCapability,
  AdoptionIssueSeverity,
  ImportRequest,
  StackSpec,
  ComposeProjectImportValidation,
  PlatformType,
  StackReleaseStatus,
  SwarmStackCompatibilityReport,
  SwarmStackCompatibilitySeverity,
  StackImportKind,
} from '@/api/generated/api.types';
import {
  formEditorClass,
  FormShell,
  type FieldChange,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  ItemSelector,
} from '@/components/custom/form-builder';
import { useState, useMemo, useEffect, useLayoutEffect, useCallback, useRef } from 'react';
import { useWorkloadReconciliation } from '@/hooks/useWorkloadReconciliation';
import { useMutate, useRead, useSaveResource } from '@/lib/hooks';
import { canShowCachedResource, requestErrorStatus } from '@/lib/request-error';
import { useParams, useSearchParams } from 'react-router';
import { ResourceSelectorField } from '@/components/custom/common';
import { MonacoEditor, MonacoToArrayEditor } from '@/lib/monaco';
import { WebhookConfigField } from '@/components/custom/webhook-config-field';
import { Switch } from '@/components/ui/switch';
import { toast } from 'sonner';
import { AlertMessage } from '@/components/custom/alert-message';
import { HostRootsNotice, supportsHostFiles, useHostRoots } from './host-roots';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { getDriftModePreset } from './drift-policy';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { GitRepositoryCompareAction } from '@/features/git-repos/browser/compare-dialog';
import { GitRepositoryBrowseAction } from '@/features/git-repos/browser/browser-dialog';
import { getSwarmComposeDiagnostics } from './swarm-compose-diagnostics';

const managedStackSources = {
  [StackSource.WebEditor]: {
    label: 'Web Editor',
    description: 'Define the stack configuration in the web editor.',
  },
  [StackSource.Git]: {
    label: 'Git',
    description: 'Sync the stack configuration from a Git repository.',
  },
};

// FormBuilder only receives the draft-safe representation. The full files
// stay in the editor until the private save request.
export type StackInput = (CreateStackInput | PatchStackInput) & {
  files?: StackFileView[];
  rowVersion?: number | null;
  hostPath?: string;
  hostInvocation?: never;
};

const EMPTY_STACK_CONFIG = {} as StackConfigView;
const EMPTY_GIT_REFS: GitRepositoryRefView[] = [];
const EMPTY_COMPOSE_PROJECTS: GitComposeProjectCandidate[] = [];
const EMPTY_RESOURCE_BINDING_LOOKUP: { name: string }[] = [];

const normalizeStackSpec = (spec: StackSpec, source: StackSource): StackSpec =>
  ({ ...spec, $type: spec?.$type ?? source }) as StackSpec;

const normalizeDisabledWebhook = <T extends Partial<StackInput> | StackConfigView>(value: T): T => {
  const spec = (value as any)?.spec;
  if (!spec?.webhook || spec.webhook.enabled) return value;

  const { webhook: _webhook, ...specWithoutWebhook } = spec;
  return {
    ...value,
    spec: specWithoutWebhook,
  };
};

const toPatchStackInput = (patch: Partial<StackInput>, original: StackConfigView): PatchStackInput => {
  const normalizedPatch = normalizeDisabledWebhook(patch);
  const data: Partial<PatchStackInput> = {};

  if ('platformId' in normalizedPatch) data.platformId = normalizedPatch.platformId;
  if ('spec' in normalizedPatch && normalizedPatch.spec) {
    data.spec = normalizeStackSpec(normalizedPatch.spec, original.stackSource) as PatchStackInput['spec'];
  }
  if ('driftPolicy' in normalizedPatch) data.driftPolicy = normalizedPatch.driftPolicy;

  return data as PatchStackInput;
};

export const StackForm = ({
  mode,
  metadataChanged,
  bindingNotice,
  disabled: readOnly,
}: {
  mode: 'add' | 'edit';
  metadataChanged?: boolean;
  bindingNotice?: boolean;
  disabled?: boolean;
}) => {
  const id = useParams().id;
  const [searchParams, setSearchParams] = useSearchParams();
  const [selectedImport, setSelectedImport] = useState<LinkReview & { path?: string }>();
  const duplicateFrom = mode === 'add' ? searchParams.get('duplicateFrom') : null;
  const importPlatform = mode === 'add' ? searchParams.get('importPlatform') : null;
  const importProject = mode === 'add' ? searchParams.get('importProject') : null;
  const requestedImportKind = mode === 'add' ? searchParams.get('importKind') : null;
  const importKind =
    requestedImportKind === StackImportKind.ComposeProject || requestedImportKind === StackImportKind.SwarmStack
      ? requestedImportKind
      : undefined;
  const isComposeImport = !!importPlatform && !!importProject;
  const importSelection =
    selectedImport && selectedImport.platformId === importPlatform && selectedImport.spec.projectName === importProject
      ? selectedImport.spec
      : undefined;
  const duplicateDraftLoadedRef = useRef<string | null>(null);
  const importDraftLoadedRef = useRef<string | null>(null);
  const validatedImportFingerprintRef = useRef<string | null>(null);
  const importConfirmationResolver = useRef<((confirmed: boolean) => void) | null>(null);
  const importSensitiveEnvironmentAsSecretsRef = useRef(true);
  const canImportSensitiveEnvironmentValuesRef = useRef(false);
  const [importConfirmationOpen, setImportConfirmationOpen] = useState(false);
  const [importValidation, setImportValidation] = useState<ComposeProjectImportValidation | null>(null);
  // Private reads bypass React Query's pending state. Only the current
  // selection may open a confirmation, even when a late response succeeds.
  const [hostComparison, setHostComparison] = useState<AbortController>();
  useLayoutEffect(() => () => hostComparison?.abort(), [hostComparison]);
  const [importSensitiveEnvironmentAsSecrets, setImportSensitiveEnvironmentAsSecrets] = useState(true);
  const [swarmPreflight, setSwarmPreflight] = useState<SwarmStackCompatibilityReport | null>(null);
  const [update, setUpdate] = useState<Partial<StackInput>>({});
  const reconcile = useWorkloadReconciliation('Stack', id);
  const { hasCapability: hasLicenseCapability } = useLicenseEntitlements();
  const automatedOperationsEnabled = hasLicenseCapability(LicenseCapability.AutomatedOperations);
  const operationalGuardrailsEnabled = hasLicenseCapability(LicenseCapability.OperationalGuardrails);
  const automaticUpdatesEnabled = automatedOperationsEnabled && operationalGuardrailsEnabled;
  const updateSensitiveEnvironmentImport = useCallback((enabled: boolean) => {
    importSensitiveEnvironmentAsSecretsRef.current = enabled;
    setImportSensitiveEnvironmentAsSecrets(enabled);
  }, []);

  const { mutateAsync: createStack, savePrivate: createWithFiles } = useMutate('createStack');
  const { mutateAsync: importComposeProject, savePrivate: importPrivate } = useMutate('importComposeProject');
  const {
    mutateAsync: validateComposeProjectImportDraft,
    savePrivate: reviewPrivate,
    isPending: isImportValidationPending,
  } = useMutate('validateComposeProjectImportDraft');
  const { mutateAsync: updateStack, savePrivate: updateWithFiles } = useMutate('updateStack');
  const { mutateAsync: preflightSwarmStack, isPending: isSwarmPreflightPending } = useMutate('preflightSwarmStack');
  const { data: stackCfg } = useRead('getStackConfig', { stackId: id });
  const { data: duplicateDraftData, isFetching: isDuplicateDraftLoading } = useRead(
    'getStackDuplicateDraft',
    { stackId: duplicateFrom ?? '' },
    { enabled: mode === 'add' && !!duplicateFrom },
  );
  const { data: importDraftData, isFetching: isImportDraftLoading } = useRead(
    'getComposeProjectImportDraft',
    {
      platformId: importPlatform ?? '',
      projectName: importProject ?? '',
      query: { importKind: importKind ?? undefined },
    },
    { enabled: mode === 'add' && isComposeImport },
  );
  // The parent subscribes to this Stack through useStackGroup. Observe its snapshot without another GET.
  const { data: stackViewData } = useRead('getStack', { stackId: id }, { enabled: false });
  const { data: resourceBindingLookupData } = useRead('lookup', {
    query: {
      TargetResourceType: LookupResourceType.ResourceBinding,
      SourceResourceType: mode === 'edit' ? LookupResourceType.Stack : undefined,
      SourceResourceId: mode === 'edit' ? id : undefined,
    },
  });

  const resource: StackConfigView | undefined = stackCfg?.data;
  const duplicateDraft = duplicateDraftData?.data;
  const importDraft = importDraftData?.data;
  const isNativeSwarmImport = importDraft?.importKind === StackImportKind.SwarmStack;
  const importedPlatformId = isComposeImport
    ? (importDraft?.source.platformId ?? importPlatform ?? undefined)
    : undefined;
  const duplicateWarnings = duplicateDraft?.warnings ?? [];
  const copyReview = useConfigurationCopyReview<StackInput>({
    title: 'Review stack copy',
    sourceName: duplicateDraft?.draft.duplicateSource?.resourceName ?? '',
    describe: (payload) => ({
      name: payload.name,
      warning:
        'Volumes and bind mounts can reuse existing data. Check the Compose file for shared networks, ports, bindings and credentials before deploying.',
    }),
  });
  const importIssues = [...(importDraft?.issues ?? []), ...(importValidation?.issues ?? [])];
  const hasRuntimeImportBlocker = (importDraft?.issues ?? []).some(
    (issue) => issue.severity === AdoptionIssueSeverity.Blocker,
  );
  const formDraftKey = isComposeImport
    ? `stack:import:${importPlatform}:${importProject}:${importKind ?? 'auto'}`
    : duplicateFrom
      ? `stack:duplicate:${duplicateFrom}`
      : `stack:${id ?? 'new'}`;
  const scopedDraftKey = useFormDraftKey(formDraftKey);
  const stackView = stackViewData?.data;
  const hasCopiedStorage = mode === 'edit' && stackView?.hasCopiedStorage === true;
  const canMoveDraftPlatform =
    mode === 'add' || (stackView?.status === StackReleaseStatus.Created && !stackView.source && !hasCopiedStorage);
  const { data: platformsData } = useRead('listPlatforms', undefined, { enabled: canMoveDraftPlatform });
  const latest = resource ?? EMPTY_STACK_CONFIG;
  const [fileEpoch, setFileEpoch] = useState(0);
  const latestSetId = latest.spec?.$type === 'Host' ? undefined : latest.spec?.fileSetId;
  const {
    data: attachedFiles,
    isFetching: loadingFiles,
    isError: fileError,
  } = useRead(
    'getStackFiles',
    { stackId: id ?? '' },
    { enabled: !!id && !!latestSetId, cacheRevision: latestSetId ?? undefined },
  );
  const canWriteFiles = !readOnly && !duplicateFrom && !isComposeImport;
  const canWriteEnv = canWriteFiles && (!id || !!stackView?.capabilities?.canWriteFiles);
  const canReadEnv = !id || !!stackView?.capabilities?.canViewResourceBindings;
  const canReveal = canReadEnv && !!stackView?.capabilities?.canRevealPrivateEnvFiles;
  const fileScope = JSON.stringify([formDraftKey, scopedDraftKey, canWriteFiles, canReadEnv, canWriteEnv, canReveal]);
  const {
    files: draftFiles,
    edit: editFiles,
    clear: clearFiles,
    status: fileDraftStatus,
    draftStorage,
    scopeChanged,
  } = useFileDraft(scopedDraftKey, fileScope, update.files);
  if (scopeChanged) {
    setUpdate({});
    setFileEpoch((n) => n + 1);
  }
  // Keep the configuration and its attachments together while the next file set loads.
  const dirty = Object.keys(update).length > 0;
  const { original: baseline, stale } = useWorkloadDraft(
    id ? fileScope : undefined,
    { rowVersion: latest.rowVersion, config: latest, attachments: attachedFiles?.data },
    dirty,
  );
  const original = baseline.config;
  const fileSetId = original.spec?.$type === 'Host' ? undefined : original.spec?.fileSetId;
  const attachments = baseline.attachments ?? (fileSetId === latestSetId ? attachedFiles?.data : undefined);
  // FormShell resets edits when its draft key changes. Wait for the initial
  // baseline, but keep a pinned draft editable during background refreshes.
  const waitingForBaseline = !!id && (!resource || !stackView || (!!fileSetId && !attachments));
  const disabled = readOnly || waitingForBaseline;
  const savedFiles = useMemo(() => {
    const metadata = fileSetId ? (attachments ?? []) : [];
    return canReadEnv ? metadata : metadata.filter((file) => file.kind === 'Config');
  }, [fileSetId, attachments, canReadEnv]);
  const files = draftFiles ?? savedFiles;
  const version = original.rowVersion ?? 0;
  const fileVersion = update.rowVersion ?? version;
  const conflict =
    fileVersion !== version ||
    (!!id && dirty && (stale || fileSetId !== latestSetId || (stackView?.rowVersion ?? 0) > version));
  const incomplete = files.filter((file) => !file.revision && file.content == null);
  const changeFiles = useCallback(
    (set: FieldChange<StackInput>) => (next: StackFileView[]) => {
      // Compare before masking. Different private edits can have the same browser draft.
      const changed = !sameWorkloadFiles(next, savedFiles);
      set({ files: editFiles(changed ? next : undefined), ...(id && { rowVersion: fileVersion }) });
    },
    [editFiles, fileVersion, id, savedFiles],
  );
  const fileProps = useMemo(
    () => ({
      stackId: id,
      files,
      saved: savedFiles,
      lookup: resourceBindingLookupData?.data,
      canWrite: canWriteFiles && !waitingForBaseline && !fileError && fileDraftStatus !== 'restoring',
      canReveal,
      canWriteEnv,
      fileDraftStatus,
    }),
    [
      id,
      files,
      canWriteFiles,
      canWriteEnv,
      fileDraftStatus,
      waitingForBaseline,
      fileError,
      canReveal,
      savedFiles,
      resourceBindingLookupData?.data,
    ],
  );
  const formOriginal = useMemo(
    () =>
      normalizeDisabledWebhook({
        ...original,
        ...(importedPlatformId && { platformId: importedPlatformId }),
        ...(savedFiles.length && { files: savedFiles.map(draftFile) }),
      }),
    [importedPlatformId, original, savedFiles],
  );
  const currentStackSource = (update as Partial<CreateStackInput>).stackSource ?? original.stackSource;
  const updatesEnabled =
    (update.spec?.updateBehavior ??
      (original.spec?.$type === 'Host' ? undefined : original.spec?.updateBehavior) ??
      StackUpdateBehavior.Disabled) !== StackUpdateBehavior.Disabled;
  const currentPlatformId = importedPlatformId ?? (update as Partial<StackInput>).platformId ?? original.platformId;
  const resolveImportConfirmation = useCallback((confirmed: boolean) => {
    const resolver = importConfirmationResolver.current;
    importConfirmationResolver.current = null;
    setImportConfirmationOpen(false);
    resolver?.(confirmed);
  }, []);
  const hostReviewVersion = useRef(0);
  const onHostReview = useCallback(() => {
    hostReviewVersion.current++;
    validatedImportFingerprintRef.current = null;
    // Drop the import handoff on edit, review or loss of access.
    if (isComposeImport) {
      setHostComparison(undefined);
      setSelectedImport(undefined);
      setImportValidation(null);
      resolveImportConfirmation(false);
    }
  }, [isComposeImport, resolveImportConfirmation]);
  const stackPlatforms = useMemo(
    () =>
      (platformsData?.data.platforms ?? []).filter(
        (platform) => platform.type === PlatformType.Docker || platform.type === PlatformType.DockerSwarm,
      ),
    [platformsData?.data.platforms],
  );
  const showHostOption =
    mode === 'add' &&
    !duplicateFrom &&
    (!isComposeImport || importDraft?.importKind === StackImportKind.ComposeProject);
  const hostPlatform = showHostOption
    ? stackPlatforms.find((platform) => platform.id === currentPlatformId)
    : undefined;
  const hostUnsupported = !!hostPlatform && !supportsHostFiles(hostPlatform);
  const discovery = useHostRoots(currentStackSource === StackSource.Host ? hostPlatform : undefined, isComposeImport);
  const hostRoots = useMemo(() => discovery.eligible.map((root) => root.id), [discovery.eligible]);
  const host = useHostSelection({
    platformId:
      currentStackSource === StackSource.Host && currentPlatformId && (hostRoots.length || discovery.canLoadFile)
        ? currentPlatformId
        : '',
    canLoadFile: discovery.canLoadFile,
    hostPath: update.hostPath,
    roots: hostRoots,
    imageRoots: discovery.eligible.filter((root) => root.canDeploy).map((root) => root.id),
    importProject: isComposeImport ? importProject : undefined,
    initialPath: importSelection && discovery.canLoadFile ? selectedImport?.path : undefined,
    initialSelection:
      importSelection && (selectedImport?.path ? discovery.canLoadFile : hostRoots.includes(importSelection.rootId))
        ? importSelection
        : undefined,
    onImport:
      !isComposeImport && currentPlatformId
        ? (spec, path) => {
            // Only identifiers enter the URL. The actual selection stays in memory.
            setSelectedImport({ platformId: currentPlatformId, spec, hostReviewId: '', path });
            setSearchParams({
              importPlatform: currentPlatformId,
              importProject: spec.projectName,
              importKind: StackImportKind.ComposeProject,
            });
          }
        : undefined,
    onReview: onHostReview,
  });
  const showSettings = !!currentStackSource && (currentStackSource !== StackSource.Host || !!host);
  const hostReview = host?.approved;
  const eligibleReview =
    hostReview &&
    hostReview.platformId === currentPlatformId &&
    (hostReview.fromFile ? discovery.canLoadFile : hostRoots.includes(hostReview.spec.rootId))
      ? hostReview
      : null;
  const hostSetup = currentStackSource === StackSource.Host && !eligibleReview;
  const resetHostFile = host?.resetFile;
  const handleHostError = useCallback(
    (error: unknown, version: number): never => {
      const problem = (error as { error?: { type?: string } } | null)?.error;
      const stale = requestErrorStatus(error) === 409 && problem?.type !== 'stack_name_conflict';
      if (version === hostReviewVersion.current && (!canShowCachedResource(error) || stale)) resetHostFile?.(error);
      throw error;
    },
    [resetHostFile],
  );
  const lockedPlatformType =
    mode === 'edit'
      ? resource?.platformType
      : duplicateFrom
        ? stackPlatforms.find((platform) => platform.id === currentPlatformId)?.type
        : undefined;
  const selectablePlatforms = useMemo(
    () =>
      lockedPlatformType ? stackPlatforms.filter((platform) => platform.type === lockedPlatformType) : stackPlatforms,
    [lockedPlatformType, stackPlatforms],
  );
  const importedPlatformSelection = useMemo(
    () =>
      isComposeImport && importDraft?.source
        ? (stackPlatforms.find((platform) => platform.id === importedPlatformId) ??
          ({ id: importDraft.source.platformId, name: importDraft.source.platformName } as PlatformView))
        : undefined,
    [importDraft, importedPlatformId, isComposeImport, stackPlatforms],
  );
  const currentPlatformType =
    stackPlatforms.find((platform) => platform.id === currentPlatformId)?.type ?? lockedPlatformType;
  const isSwarmStack = currentPlatformType === PlatformType.DockerSwarm;
  const composeEdited = useRef(false);
  const starter = isSwarmStack ? swarmStarter : standaloneStarter;
  const formUpdate = useMemo(() => {
    const draft = normalizeDisabledWebhook(update);
    if (
      mode === 'add' &&
      currentStackSource === StackSource.WebEditor &&
      draft.spec?.$type !== 'Git' &&
      draft.spec?.composeFile == null
    ) {
      return { ...draft, spec: { ...draft.spec, $type: 'WebEditor' as const, composeFile: starter } };
    }
    return draft;
  }, [update, mode, currentStackSource, starter]);
  const managedBindings = (spec?: StackSpec) => (spec?.$type === 'Host' ? undefined : spec?.buildImageBindings);
  const boundBuildServices = useMemo(
    () =>
      (
        managedBindings(formUpdate.spec as StackSpec | undefined) ??
        managedBindings(formOriginal.spec as StackSpec | undefined) ??
        []
      ).map((binding) => binding.serviceName),
    [formOriginal.spec, formUpdate.spec],
  );
  const currentGitRepoId = (update as any)?.spec?.gitRepoId ?? (original.spec as any)?.gitRepoId ?? null;
  const currentGitBranch = (update as any)?.spec?.branch ?? (original.spec as any)?.branch ?? null;
  // An explicit null clears the saved rollback pin.
  const currentPinnedCommit =
    update.spec && 'commitSha' in update.spec
      ? update.spec.commitSha
      : original.spec?.$type === 'Git'
        ? original.spec.commitSha
        : null;
  const { data: gitRepositoryData, isFetching: isGitRepositoryLoading } = useRead(
    'getGitRepository',
    { id: currentGitRepoId ?? '' },
    { enabled: currentStackSource === StackSource.Git && !!currentGitRepoId },
  );
  const currentGitRepository = gitRepositoryData?.data;
  const { data: gitRefsData } = useRead(
    'getGitRepositoryRefs',
    { id: currentGitRepoId ?? '' },
    { enabled: currentStackSource === StackSource.Git && !!currentGitRepoId },
  );
  const gitRefs = gitRefsData?.data.refs ?? EMPTY_GIT_REFS;
  const selectedBranchRef = gitRefs.find((ref) => ref.branch === currentGitBranch);
  const deployedCommit =
    currentGitRepository && stackView?.source?.gitRepositoryId === currentGitRepository.id
      ? getDeployedStackCommit(stackView)
      : undefined;
  const synchronizedCommit = currentPinnedCommit || selectedBranchRef?.resolvedCommitSha;
  const canDiscoverGitPaths = currentStackSource === StackSource.Git && !!currentGitRepoId && !!currentGitBranch;
  const {
    data: gitComposeDiscoveryData,
    isFetching: isDiscoveringGitPaths,
    isSuccess: gitComposeDiscoveryReady,
    error: gitComposeDiscoveryError,
    refetch: refreshGitComposeDiscovery,
  } = useRead(
    'discoverGitRepositoryComposeProjects',
    { id: currentGitRepoId ?? '', query: { branch: currentGitBranch ?? undefined } },
    { enabled: canDiscoverGitPaths },
  );
  const gitComposeProjects = gitComposeDiscoveryData?.data.projects ?? EMPTY_COMPOSE_PROJECTS;
  const discoveredComposePaths = useMemo(
    () => [...new Set(gitComposeProjects.flatMap((project) => project.composePaths.map(normalizeGitPath)))],
    [gitComposeProjects],
  );
  const discoveredEnvFilePaths = useMemo(
    () => [...new Set(gitComposeProjects.flatMap((project) => project.envFilePaths.map(normalizeGitPath)))],
    [gitComposeProjects],
  );
  const effectiveResourceBindings = resourceBindingLookupData?.data ?? EMPTY_RESOURCE_BINDING_LOOKUP;
  const effectiveConfigurationNames = useMemo(
    () =>
      [
        ...new Set([
          ...effectiveResourceBindings.map((entry) => entry.name),
          ...(importSensitiveEnvironmentAsSecrets ? (importValidation?.importableSensitiveEnvironmentNames ?? []) : []),
        ]),
      ].sort(),
    [
      effectiveResourceBindings,
      importSensitiveEnvironmentAsSecrets,
      importValidation?.importableSensitiveEnvironmentNames,
    ],
  );
  useEffect(() => {
    if (!duplicateFrom || !duplicateDraft?.draft || duplicateDraftLoadedRef.current === duplicateFrom) return;

    duplicateDraftLoadedRef.current = duplicateFrom;
    setUpdate(duplicateDraft.draft as Partial<StackInput>);
  }, [duplicateFrom, duplicateDraft?.draft]);

  useEffect(() => {
    if (!isComposeImport) {
      importDraftLoadedRef.current = null;
      return;
    }
    if (!importDraft?.draft) return;

    const draftId = `${importPlatform}:${importProject}`;
    if (importDraftLoadedRef.current === draftId) return;

    importDraftLoadedRef.current = draftId;
    const draft = importDraft.draft as Partial<StackInput>;
    setUpdate((previous) => {
      if (importSelection) return { ...draft, stackSource: StackSource.Host };
      // FormBuilder can restore this project's path before the import defaults arrive.
      if (previous.stackSource === StackSource.Host && previous.platformId === importPlatform && previous.hostPath) {
        return { ...draft, ...previous };
      }
      return draft;
    });
  }, [isComposeImport, importDraft?.draft, importPlatform, importProject, importSelection]);

  const setFormUpdate = useCallback(
    (value: Parameters<typeof setUpdate>[0]) => {
      setSwarmPreflight(null);
      setHostComparison(undefined);
      setUpdate((previous) => {
        const changed = typeof value === 'function' ? value(previous) : value;
        const next = importedPlatformId ? { ...changed, platformId: importedPlatformId } : changed;
        if (!isComposeImport || !importProject) return next;

        const source = (next as Partial<CreateStackInput>).stackSource;
        if (!source || source === StackSource.Host) return next;

        const spec = (next as Partial<CreateStackInput>).spec as Partial<StackSpec> | undefined;
        return {
          ...next,
          stackSource: source,
          spec: {
            ...(spec ?? {}),
            $type: source,
            projectName: importProject,
            destroyBeforeDeploy: false,
          } as StackSpec,
          driftPolicy: getDriftModePreset(StackDriftMode.Disabled),
        };
      });
    },
    [importProject, isComposeImport, importedPlatformId],
  );

  useEffect(() => {
    if (metadataChanged && scopedDraftKey) localStorage.removeItem(scopedDraftKey);
  }, [metadataChanged, scopedDraftKey]);

  const { save: handleSave, isPending } = useSaveResource<StackInput, any>({
    mode,
    basePath: 'stacks',
    entityName: 'Stack',
    onCreate: (payload) => {
      const input = payload as CreateStackInput;
      const { name, description, tagIds, stackSource, platformId } = input;
      const review = stackSource === StackSource.Host ? eligibleReview : null;
      if (stackSource === StackSource.Host && (!review || review.platformId !== platformId)) {
        throw new Error('Review the selected Host files before linking.');
      }
      const spec = review?.spec ?? normalizeStackSpec(input.spec, stackSource);
      if (spec.$type !== stackSource) throw new Error('Stack source and specification type must match.');
      // Only the source and its review vary. Never spread a managed draft into a Host request.
      const stack = { name, description, tagIds, stackSource, spec };
      const version = hostReviewVersion.current;
      if (isComposeImport) {
        const previewFingerprint = validatedImportFingerprintRef.current;
        if (!importDraft || !previewFingerprint || (review && review.spec.projectName !== importProject)) {
          throw new Error('Validate the Compose source before importing it.');
        }
        const data: ImportRequest = {
          ...stack,
          previewFingerprint,
          importKind: importDraft.importKind,
          importSensitiveEnvironmentAsSecrets:
            !review &&
            !isNativeSwarmImport &&
            canImportSensitiveEnvironmentValuesRef.current &&
            importSensitiveEnvironmentAsSecretsRef.current,
          ...(review && { acknowledgeAutomaticHostMembership: review.automaticHostMembership }),
        };
        const request = { platformId: importPlatform, projectName: importProject, data };
        return review
          ? importPrivate(request).catch((error) => handleHostError(error, version))
          : importComposeProject(request);
      }

      if (spec.$type === 'Host') {
        if (!review?.hostReviewId) throw new Error('Review the selected Host files before linking.');
        return createWithFiles({ data: { ...stack, platformId, hostReviewId: review.hostReviewId } }).catch((error) =>
          handleHostError(error, version),
        );
      }
      const data = { ...input, spec };
      if (update.files) return createWithFiles({ data: { ...data, spec: { ...spec, files: files.map(fileForSave) } } });
      return createStack({ data });
    },
    onUpdate: async () => {
      if (!id) throw new Error('A Stack ID is required to update this Stack.');
      if (conflict) throw new Error('The Stack changed. Reset the form before saving.');
      const data = toPatchStackInput(update, original);
      if (update.files)
        return updateWithFiles({
          stackId: id,
          data: {
            ...data,
            rowVersion: fileVersion,
            spec: { ...original.spec, ...data.spec, files: files.map(fileForSave) },
          },
        });
      return updateStack({ stackId: id, data: { ...data, rowVersion: original.rowVersion } });
    },
    onRefresh: reconcile,
  });

  const confirmComposeImport = useCallback(
    async (payload: StackInput) => {
      if (!importPlatform || !importProject) return false;

      const createPayload = payload as CreateStackInput;
      const host = createPayload.stackSource === StackSource.Host;
      if (
        host &&
        (hostComparison ||
          !eligibleReview ||
          eligibleReview.platformId !== importPlatform ||
          eligibleReview.spec.projectName !== importProject)
      )
        return false;
      const version = hostReviewVersion.current;
      const request = {
        platformId: importPlatform,
        projectName: importProject,
        data: {
          name: createPayload.name,
          stackSource: createPayload.stackSource,
          spec:
            host && eligibleReview
              ? eligibleReview.spec
              : normalizeStackSpec(createPayload.spec, createPayload.stackSource),
          ...(host && eligibleReview?.automaticHostMembership && { automaticHostMembership: true }),
          importKind: importDraft?.importKind,
        },
      };
      let validation: ComposeProjectImportValidation;
      if (host) {
        const comparison = new AbortController();
        const { signal } = comparison;
        setHostComparison(comparison);
        try {
          validation = (await reviewPrivate({ ...request, params: { signal } })).data;
          if (signal.aborted || version !== hostReviewVersion.current) return false;
        } catch (error) {
          if (signal.aborted) return false;
          return handleHostError(error, version);
        } finally {
          if (!signal.aborted) setHostComparison(undefined);
        }
      } else {
        validation = (await validateComposeProjectImportDraft(request)).data;
      }
      setImportValidation(validation);
      canImportSensitiveEnvironmentValuesRef.current = validation.canImportSensitiveEnvironmentValues;
      validatedImportFingerprintRef.current = null;
      if (validation.issues.some((issue) => issue.severity === AdoptionIssueSeverity.Blocker)) {
        toast.error('The selected source does not match the running Compose project.');
        return false;
      }

      validatedImportFingerprintRef.current = validation.previewFingerprint;
      return new Promise<boolean>((resolve) => {
        importConfirmationResolver.current = resolve;
        setImportConfirmationOpen(true);
      });
    },
    [
      eligibleReview,
      handleHostError,
      hostComparison,
      reviewPrivate,
      importDraft?.importKind,
      importPlatform,
      importProject,
      validateComposeProjectImportDraft,
    ],
  );

  const confirmSave = useCallback(
    async (payload: StackInput) => {
      if (isComposeImport) return confirmComposeImport(payload);

      const platformType =
        stackPlatforms.find((platform) => platform.id === payload.platformId)?.type ?? lockedPlatformType;
      if (platformType !== PlatformType.DockerSwarm) {
        setSwarmPreflight(null);
        return true;
      }

      if (swarmPreflight?.isCompatible && swarmPreflight.issues.length > 0) return true;

      const response = await preflightSwarmStack({
        data: {
          name: payload.name ?? original.name ?? '',
          platformId: payload.platformId ?? original.platformId ?? '',
          stackSource: payload.stackSource ?? original.stackSource,
          spec: normalizeStackSpec(payload.spec, payload.stackSource ?? original.stackSource),
          driftPolicy: payload.driftPolicy,
        },
      });
      setSwarmPreflight(response.data);
      if (!response.data.isCompatible) {
        toast.error('Resolve the Swarm compatibility errors before saving.');
      } else if (response.data.issues.length > 0) {
        toast.warning('Review the Swarm portability warnings, then save again to continue.');
        return false;
      }

      return response.data.isCompatible;
    },
    [
      confirmComposeImport,
      isComposeImport,
      lockedPlatformType,
      original.name,
      original.platformId,
      original.stackSource,
      preflightSwarmStack,
      stackPlatforms,
      swarmPreflight,
    ],
  );

  const schema = useMemo(
    () => ({
      general: defineSection<StackInput>({
        title: '',
        items: [
          ...(canMoveDraftPlatform
            ? [
                defineField<StackInput, 'platformId'>({
                  key: 'platformId',
                  navigation: { icon: CitadelIcons.Platform },
                  label: 'Platform',
                  required: true,
                  disabled: isComposeImport,
                  inlineDescription: true,
                  description: lockedPlatformType
                    ? `Select another ${lockedPlatformType === PlatformType.DockerSwarm ? 'Docker Swarm' : 'Docker Standalone'} platform.`
                    : 'The platform type (Standalone or Swarm) is fixed after creation.',
                  render: (value, set) => (
                    <ResourceSelectorField<PlatformView>
                      sourceType={LookupResourceType.Stack}
                      targetType={LookupResourceType.Platform}
                      selected={importedPlatformSelection ?? value}
                      items={selectablePlatforms}
                      isItemDisabled={(platform) =>
                        currentStackSource === StackSource.Host && !supportsHostFiles(platform)
                      }
                      renderItem={(platform) => (
                        <span className="flex min-w-0 items-center justify-between gap-3">
                          <span className="truncate">{platform.name}</span>
                          <span className="shrink-0 text-xs text-muted-foreground">
                            {platform.type === PlatformType.DockerSwarm ? 'Swarm' : 'Standalone'}
                          </span>
                        </span>
                      )}
                      onSelect={(platform) => {
                        const swarm = platform?.type === PlatformType.DockerSwarm;
                        set((previous) => {
                          const spec = previous.spec;
                          const replaceStarter =
                            mode === 'add' &&
                            !duplicateFrom &&
                            !isComposeImport &&
                            !composeEdited.current &&
                            spec?.$type === 'WebEditor' &&
                            spec.composeFile === starter;
                          return {
                            platformId: platform?.id,
                            ...(platform?.id !== currentPlatformId && { hostPath: undefined }),
                            ...(swarm && { driftPolicy: getDriftModePreset(StackDriftMode.Disabled) }),
                            ...((swarm || replaceStarter) && {
                              spec: {
                                ...spec,
                                ...(replaceStarter && { composeFile: swarm ? swarmStarter : standaloneStarter }),
                                ...(swarm && { destroyBeforeDeploy: false, preDeploy: null, postDeploy: null }),
                              } as StackSpec,
                            }),
                          };
                        });
                      }}
                      placeholder="Select Platform"
                      allowClear={false}
                    />
                  ),
                }),
              ]
            : []),
          ...(mode === 'add'
            ? [
                resourceDetails({
                  namePlaceholder: 'stack-name',
                  disabled,
                }),
                defineField<StackInput>({
                  label: 'Stack Source',
                  key: 'stackSource',
                  navigation: { icon: CitadelIcons.Stack },
                  inlineDescription: true,
                  description:
                    hostSetup && !hostPlatform
                      ? 'Select a Linux Standalone platform to load Host files.'
                      : currentStackSource && !hostSetup
                        ? 'The stack source is fixed once chosen.'
                        : 'Select where the stack configuration is managed.',
                  required: true,
                  disabled: !!currentStackSource && currentStackSource !== StackSource.Host,
                  validate: (v) => (!v ? 'Source is required' : null),
                  render: (val, set) => {
                    return (
                      <div className="space-y-4">
                        <ItemSelector
                          collection={
                            showHostOption || currentStackSource === StackSource.Host
                              ? {
                                  ...managedStackSources,
                                  [StackSource.Host]: {
                                    label: 'Host files',
                                    description: hostUnsupported
                                      ? 'Requires a Linux Standalone platform.'
                                      : 'Link the stack to Compose files on the Docker host.',
                                    disabled: hostUnsupported,
                                  },
                                }
                              : managedStackSources
                          }
                          value={val}
                          disabled={disabled || (!!currentStackSource && !hostSetup)}
                          onChange={(v: StackSource) =>
                            set((previous) => ({
                              stackSource: v,
                              ...(v !== StackSource.Host && {
                                hostPath: undefined,
                                spec: normalizeStackSpec((previous.spec ?? {}) as StackSpec, v),
                              }),
                            }))
                          }
                        />
                        {hostSetup && hostPlatform && (!discovery.canLoadFile || host?.fileAccessDenied) && (
                          <HostRootsNotice
                            discovery={discovery}
                            clearPath={
                              update.hostPath && (discovery.fileAccessDenied || host?.fileAccessDenied)
                                ? () => set({ hostPath: undefined })
                                : undefined
                            }
                          />
                        )}
                      </div>
                    );
                  },
                }),
              ]
            : []),
          ...(currentStackSource === StackSource.Git
            ? [
                defineGroupField<StackInput>({
                  id: 'git_stack_source',
                  navigation: { icon: CitadelIcons.GitRepository },
                  label: 'Git Stack',
                  title: 'Git Stack',
                  description:
                    'Select a repository branch and the Compose files that define this stack. Use one stack per Compose project in a monorepo.',
                  items: [
                    defineField<StackInput, 'spec.gitRepoId'>({
                      key: 'spec.gitRepoId',
                      label: 'Git Repository',
                      required: true,
                      inlineDescription: true,
                      description: 'Repository that contains the Compose project for this stack.',
                      validate: (v) => (!v ? 'Git repository is required' : null),
                      render: (value, set) => (
                        <div className="flex w-full max-w-lg items-center gap-2">
                          <ResourceSelectorField
                            sourceType={LookupResourceType.Stack}
                            targetType={LookupResourceType.GitRepository}
                            sourceResourceId={id}
                            selected={value}
                            onSelect={(v: { id: string } | undefined) =>
                              set((prev) => ({
                                spec: {
                                  ...(prev.spec as any),
                                  $type: 'Git',
                                  gitRepoId: v?.id ?? '',
                                  branch: undefined,
                                } as any,
                              }))
                            }
                            placeholder="Select Git Repository"
                            className="max-w-none flex-1"
                          />
                          <GitRepositoryBrowseAction
                            resource={currentGitRepository}
                            title="Browse"
                            branch={currentGitBranch}
                            commitSha={currentPinnedCommit}
                            loading={isGitRepositoryLoading}
                            className="flex-none"
                            disabledReason={
                              currentGitRepoId
                                ? 'The selected repository is unavailable.'
                                : 'Select a repository to browse.'
                            }
                          />
                        </div>
                      ),
                    }),
                    defineField<StackInput, 'spec.branch'>({
                      key: 'spec.branch',
                      label: 'Branch',
                      required: true,
                      description:
                        'Branch to fetch, discover paths from, and track for updates. Required even when a commit pin is set.',
                      validate: (v) => (!v ? 'Branch is required' : null),
                      render: (value, set) => (
                        <GitBranchField
                          repoId={currentGitRepoId}
                          value={value}
                          refs={gitRefs}
                          disabled={disabled}
                          onChange={(v) =>
                            set((prev) => ({
                              spec: {
                                ...(prev.spec as any),
                                $type: 'Git',
                                branch: v,
                              } as any,
                            }))
                          }
                        />
                      ),
                    }),
                    defineField<StackInput, 'spec.commitSha'>({
                      key: 'spec.commitSha',
                      label: 'Pin Commit SHA',
                      description:
                        'Enter a full commit SHA to stay on that revision. Clear it to resume branch updates and Git push webhooks.',
                      validate: validateCommitSha,
                      render: (value, set) => (
                        <div className="flex flex-col gap-2">
                          <FieldInput
                            value={value}
                            onChange={(v) =>
                              set((prev) => ({
                                spec: {
                                  ...(prev.spec as any),
                                  $type: 'Git',
                                  commitSha: v || null,
                                } as any,
                              }))
                            }
                            placeholder="Optional commit SHA"
                          />
                          {value ? (
                            <p className="text-xs text-muted-foreground">
                              This stack will reapply this commit until the pin is removed or changed.
                            </p>
                          ) : null}
                          <GitSourceStateHint
                            currentCommitSha={deployedCommit}
                            latestCommitSha={selectedBranchRef?.resolvedCommitSha}
                            pinnedCommitSha={currentPinnedCommit}
                          />
                        </div>
                      ),
                    }),
                    defineField<StackInput, 'spec.composePaths'>({
                      key: 'spec.composePaths',
                      label: 'Compose Paths',
                      required: true,
                      description:
                        'Compose files relative to the repository root. Order matters: base file first, overrides after.',
                      validate: (v) =>
                        validateGitPathList(v, { required: true, requireFile: true }) ??
                        validateDiscoveredPathList(
                          v,
                          discoveredComposePaths,
                          gitComposeDiscoveryReady,
                          'compose files',
                        ),
                      hideValidationMessage: true,
                      render: (value, set) => (
                        <GitDiscoveredPathsField
                          canDiscover={canDiscoverGitPaths}
                          discoveredPaths={discoveredComposePaths}
                          discoveryReady={gitComposeDiscoveryReady}
                          discovering={isDiscoveringGitPaths}
                          discoveryError={gitComposeDiscoveryError}
                          title="Discover compose paths"
                          unavailableMessage="Select a repository and branch first."
                          emptyMessage="No compose files were found on this branch."
                          helperText="# compose.yml"
                          requiredMessage="At least one path is required."
                          completionItemDetail="Discovered compose file"
                          validateItem={validateGitDiscoveredPathItem({
                            requireFile: true,
                            discoveredPaths: discoveredComposePaths,
                            discoveryReady: gitComposeDiscoveryReady,
                            label: 'compose files',
                          })}
                          disabled={disabled}
                          value={value}
                          onRefresh={refreshGitComposeDiscovery}
                          onChange={(v: string[] | undefined) =>
                            set((prev) => ({
                              spec: {
                                ...(prev.spec as any),
                                $type: 'Git',
                                composePaths: (v ?? []).map(normalizeGitPath).filter(Boolean),
                              } as any,
                            }))
                          }
                        />
                      ),
                    }),
                    defineField<StackInput, 'spec.composeEnvFilesFromRepo'>({
                      key: 'spec.composeEnvFilesFromRepo',
                      label: 'Compose Env Files',
                      description:
                        'Optional env files from the Git snapshot, passed to Docker Compose before Citadel-generated variables. Values from the Variables tab override duplicate keys.',
                      validate: (v) =>
                        validateGitPathList(v, { requireFile: true }) ??
                        validateDiscoveredPathList(v, discoveredEnvFilePaths, gitComposeDiscoveryReady, 'env files'),
                      hideValidationMessage: true,
                      render: (value, set) => (
                        <GitDiscoveredPathsField
                          canDiscover={canDiscoverGitPaths}
                          discoveredPaths={discoveredEnvFilePaths}
                          discoveryReady={gitComposeDiscoveryReady}
                          discovering={isDiscoveringGitPaths}
                          discoveryError={gitComposeDiscoveryError}
                          title="Discover env files"
                          unavailableMessage="Select a repository and branch first."
                          emptyMessage="No env files were found on this branch."
                          value={value ?? (original.spec as any)?.additionalEnvFileFromRepo}
                          helperText="# .env"
                          completionItemDetail="Discovered env file"
                          validateItem={validateGitDiscoveredPathItem({
                            requireFile: true,
                            discoveredPaths: discoveredEnvFilePaths,
                            discoveryReady: gitComposeDiscoveryReady,
                            label: 'env files',
                          })}
                          disabled={disabled}
                          onRefresh={refreshGitComposeDiscovery}
                          onChange={(v: string[] | undefined) =>
                            set((prev) => ({
                              spec: {
                                ...(prev.spec as any),
                                $type: 'Git',
                                composeEnvFilesFromRepo: (v ?? []).map(normalizeGitPath).filter(Boolean),
                              } as any,
                            }))
                          }
                        />
                      ),
                    }),
                  ],
                }),
                defineField<StackInput, 'spec.fileSetId'>({
                  key: 'spec.fileSetId',
                  navigation: { icon: Files },
                  ignoreFormDisabled: true,
                  dirtyKey: 'files',
                  label: 'Files',
                  inlineDescription: true,
                  description: 'Private attachments are staged after the selected Git env files.',
                  render: (_, set) => (
                    <div className="space-y-3">
                      {!isComposeImport && currentGitRepository && (
                        <div className="flex flex-wrap items-center gap-2 text-sm">
                          <span>Source files</span>
                          {deployedCommit && (
                            <GitRepositoryBrowseAction
                              resource={currentGitRepository}
                              branch={currentGitBranch}
                              commitSha={deployedCommit}
                              title={'Deployed · ' + shortSha(deployedCommit)}
                            />
                          )}
                          {synchronizedCommit && (
                            <GitRepositoryBrowseAction
                              resource={currentGitRepository}
                              branch={currentGitBranch}
                              commitSha={synchronizedCommit}
                              title={
                                (currentPinnedCommit ? 'Pinned' : deployedCommit ? 'Latest' : 'Synchronized source') +
                                ' · ' +
                                shortSha(synchronizedCommit)
                              }
                            />
                          )}
                          {deployedCommit && synchronizedCommit && deployedCommit !== synchronizedCommit && (
                            <GitRepositoryCompareAction
                              repositoryId={currentGitRepository.id}
                              repositoryName={currentGitRepository.name}
                              baseCommitSha={deployedCommit}
                              headCommitSha={synchronizedCommit}
                            />
                          )}
                          {synchronizedCommit && (
                            <code className="break-all text-xs text-muted-foreground">{synchronizedCommit}</code>
                          )}
                        </div>
                      )}
                      <StackFiles
                        key={fileEpoch}
                        git
                        {...fileProps}
                        change={changeFiles(set)}
                        directory={(update.spec as any)?.workingDirectory ?? (original.spec as any)?.workingDirectory}
                      />
                    </div>
                  ),
                }),
              ]
            : currentStackSource === StackSource.WebEditor
              ? [
                  defineGroupField<StackInput>({
                    id: 'manual_stack_source',
                    navigation: { icon: Files },
                    label: 'Files',
                    items: [
                      defineField<StackInput, 'spec.composeFile'>({
                        key: 'spec.composeFile',
                        ignoreFormDisabled: true,
                        dirtyKey: update.files ? 'files' : 'spec.composeFile',
                        label: 'Files',
                        required: true,
                        validate: (v) => (!v ? 'Compose file is required' : null),
                        render: (value, set) => (
                          <StackFiles
                            key={fileEpoch}
                            compose={value}
                            savedCompose={original.spec?.$type === 'WebEditor' ? original.spec.composeFile : undefined}
                            bindings={effectiveConfigurationNames}
                            git={false}
                            {...fileProps}
                            change={changeFiles(set)}>
                            <MonacoEditor
                              language="yaml"
                              readOnly={!!disabled}
                              filename={isSwarmStack ? 'swarm-compose.yaml' : 'compose.yaml'}
                              value={value ?? ''}
                              diagnostics={
                                isSwarmStack ? getSwarmComposeDiagnostics(value ?? '', boundBuildServices) : []
                              }
                              completionItems={effectiveConfigurationNames}
                              completionItemDetail="Citadel variable or secret"
                              completionMode="variable"
                              onValueChange={(v) => {
                                if (disabled) return;
                                composeEdited.current = true;
                                set((prev) => ({
                                  spec: {
                                    ...(prev.spec as any),
                                    $type: 'WebEditor',
                                    composeFile: v,
                                  } as any,
                                }));
                              }}
                            />
                          </StackFiles>
                        ),
                      }),
                    ],
                  }),
                ]
              : []),

          ...(host ? [host.files] : []),
          ...(showSettings
            ? imageAndUpdateFields(
                host?.imageOptions ?? {
                  host: false,
                  stackId: id,
                  disabled,
                  git: currentStackSource === StackSource.Git,
                  swarm: isSwarmStack,
                  updatesEnabled,
                  automaticUpdatesEnabled,
                  automated: automatedOperationsEnabled,
                  duplicating: !!duplicateFrom,
                },
              )
            : []),
          ...(host?.review ?? []),
        ],
      }),
      ...(showSettings
        ? {
            Advanced: defineSection<StackInput>({
              title: 'Advanced',
              items: [
                composeSettings(
                  host?.settings ?? [
                    defineField<StackInput, 'spec.envFilePath'>({
                      key: 'spec.envFilePath',
                      label: 'Generated env file path',
                      inlineDescription: true,
                      description: 'Project-relative path. Leave blank to keep the file private.',
                      render: (value, set) => (
                        <FieldInput
                          value={value}
                          onChange={(v) =>
                            set((prev) => ({
                              spec: {
                                ...prev.spec!,
                                $type: currentStackSource,
                                envFilePath: v || null,
                              } as StackSpec,
                            }))
                          }
                          id="spec.envFilePath"
                          className="scroll-mt-24"
                          placeholder="Default generated path"
                        />
                      ),
                    }),
                    projectNameField(isComposeImport),
                  ],
                ),
                ...(currentStackSource === StackSource.Git
                  ? [
                      defineGroupField<StackInput>({
                        id: 'git_stack_paths',
                        navigation: { icon: FolderGit2 },
                        label: 'Git Source Paths',
                        title: 'Git Source Paths',
                        description:
                          'Advanced path controls for monorepos. Defaults work for most stacks when compose files live beside their assets.',
                        items: [
                          workingDirectoryField(),
                          defineField<StackInput, 'spec.watchPaths'>({
                            key: 'spec.watchPaths',
                            label: 'Watch Paths',
                            description:
                              'Optional paths used to decide whether a commit affects this stack. Leave empty to watch the working directory, compose files, and repo env files.',
                            validate: (v) => validateGitPathList(v),
                            hideValidationMessage: true,
                            render: (value, set) => (
                              <MonacoToArrayEditor
                                className={formEditorClass}
                                value={value}
                                helperText="# stacks/mystack/**"
                                language="string_list"
                                unique
                                duplicateMessage={duplicatePathMessage}
                                validateItem={validateGitPathItem()}
                                onChange={(v: string[] | undefined) =>
                                  set((prev) => ({
                                    spec: {
                                      ...(prev.spec as any),
                                      $type: 'Git',
                                      watchPaths: (v ?? []).map(normalizeGitPath).filter(Boolean),
                                    } as any,
                                  }))
                                }
                              />
                            ),
                          }),
                        ],
                      }),
                      defineGroupField<StackInput>({
                        id: 'webhook',
                        navigation: { icon: CitadelIcons.Webhook },
                        label: 'Webhook',
                        title: 'Webhook',
                        description: 'Trigger a deploy from your Git provider when this branch receives a push.',
                        items: [
                          defineField<StackInput, 'spec.webhook'>({
                            key: 'spec.webhook',
                            label: 'Enabled',
                            render: (value, set) => (
                              <WebhookConfigField
                                resourceType="stack"
                                resourceId={id}
                                execution="deploy"
                                value={value ?? null}
                                defaultBranch={currentGitBranch}
                                disabled={disabled || !!duplicateFrom}
                                onChange={(webhook) =>
                                  set((prev) => ({
                                    spec: {
                                      ...(original.spec as any),
                                      ...(prev.spec as any),
                                      $type: 'Git',
                                      webhook,
                                    } as any,
                                  }))
                                }
                              />
                            ),
                          }),
                        ],
                      }),
                    ]
                  : []),
                ...(!isSwarmStack
                  ? deploymentFields({
                      host: !!host,
                      draftPolicy: update.driftPolicy,
                      originalPolicy: original.driftPolicy,
                      isComposeImport,
                      disabled,
                      duplicating: !!duplicateFrom,
                      operationalGuardrailsEnabled,
                    })
                  : []),
              ],
            }),
          }
        : {}),
    }),
    [
      duplicateFrom,
      disabled,
      mode,
      id,
      currentStackSource,
      currentPlatformId,
      update.hostPath,
      discovery,
      hostPlatform,
      hostUnsupported,
      showHostOption,
      hostSetup,
      showSettings,
      host,
      updatesEnabled,
      currentGitRepoId,
      currentGitBranch,
      currentPinnedCommit,
      currentGitRepository,
      isGitRepositoryLoading,
      original.driftPolicy,
      update.driftPolicy,
      canDiscoverGitPaths,
      discoveredComposePaths,
      discoveredEnvFilePaths,
      gitComposeDiscoveryReady,
      gitComposeDiscoveryError,
      isDiscoveringGitPaths,
      refreshGitComposeDiscovery,
      original.spec,
      gitRefs,
      automatedOperationsEnabled,
      automaticUpdatesEnabled,
      operationalGuardrailsEnabled,
      selectedBranchRef?.resolvedCommitSha,
      deployedCommit,
      synchronizedCommit,
      effectiveConfigurationNames,
      fileProps,
      changeFiles,
      update.files,
      fileEpoch,
      update.spec,
      boundBuildServices,
      isComposeImport,
      isSwarmStack,
      canMoveDraftPlatform,
      lockedPlatformType,
      selectablePlatforms,
      importedPlatformSelection,
      starter,
    ],
  );

  return (
    <div className="flex flex-col gap-3">
      {hasCopiedStorage && (
        <AlertMessage type="info" title="Platform locked">
          Copied volumes belong to this platform. Create another copy to use a different platform.
        </AlertMessage>
      )}
      {duplicateFrom && (
        <AlertMessage type="info" title={isDuplicateDraftLoading ? 'Loading duplicate draft' : 'Duplicate draft'}>
          No stack has been created yet. Review the copied configuration, then save it to create the stack.
        </AlertMessage>
      )}
      {duplicateWarnings.map((warning) => (
        <AlertMessage key={`${warning.code}:${warning.fieldPath ?? ''}`} type="warning" title={warning.code}>
          {warning.message}
        </AlertMessage>
      ))}
      {isComposeImport && (
        <AlertMessage
          type="info"
          title={
            isImportDraftLoading
              ? importKind === StackImportKind.SwarmStack
                ? 'Inspecting Docker Stack'
                : 'Inspecting Compose project'
              : isNativeSwarmImport
                ? 'Import Docker Stack'
                : 'Import Compose project'
          }>
          Select the source that defines this {isNativeSwarmImport ? 'Docker Stack' : 'project'}. Citadel will compare
          it with the running services, then associate the existing runtime without applying or restarting it.{' '}
          {!isNativeSwarmImport && isSwarmStack && 'The first Apply will convert it to a native Docker Swarm Stack.'}
        </AlertMessage>
      )}
      {isComposeImport && importDraft && !isNativeSwarmImport && currentStackSource !== StackSource.Host && (
        <div className="flex flex-col items-start gap-2 rounded-md border p-3">
          <div className="flex min-w-0 gap-3">
            <KeyRound className="mt-0.5 h-4 w-4 shrink-0 text-muted-foreground" />
            <div className="min-w-0">
              <div className="text-sm font-medium">Import detected values as Citadel secrets</div>
              <div className="mt-1 text-xs text-muted-foreground">
                {importValidation?.canImportSensitiveEnvironmentValues
                  ? `Encrypt and bind ${importValidation.importableSensitiveEnvironmentNames.join(', ')} to this Stack.`
                  : 'Encrypt and bind matching sensitive values referenced by the reviewed Compose source.'}{' '}
                The values never leave the server.
              </div>
            </div>
          </div>
          <Switch
            className="ml-7"
            checked={importSensitiveEnvironmentAsSecrets}
            onCheckedChange={updateSensitiveEnvironmentImport}
            aria-label="Import detected values as Citadel secrets"
          />
        </div>
      )}
      {importIssues.map((issue) => (
        <AlertMessage
          key={`${issue.code}:${issue.fieldPath ?? issue.message}`}
          type={issue.severity === AdoptionIssueSeverity.Blocker ? 'error' : 'warning'}
          title={issue.severity === AdoptionIssueSeverity.Blocker ? 'Import blocked' : 'Review required'}>
          {issue.message}
        </AlertMessage>
      ))}
      {importValidation && (
        <AlertMessage type="info" title="Source comparison">
          {
            importValidation.services.filter(
              (service) => Number(service.runtimeContainerCount) > 0 && service.definedInSource,
            ).length
          }{' '}
          of {importDraft?.source.services.length ?? 0} running services match the selected source.
        </AlertMessage>
      )}
      {isSwarmStack && !isComposeImport && (
        <AlertMessage type="info" title="Docker Swarm Stack">
          Saving validates this Stack for Docker Swarm. Select Apply after saving to deploy it to the cluster.
        </AlertMessage>
      )}
      {swarmPreflight?.issues.map((issue) => (
        <AlertMessage
          key={`${issue.code}:${issue.fieldPath ?? issue.message}`}
          type={issue.severity === SwarmStackCompatibilitySeverity.Error ? 'error' : 'warning'}
          title={
            issue.severity === SwarmStackCompatibilitySeverity.Error ? 'Compatibility error' : 'Portability warning'
          }>
          {issue.message}
        </AlertMessage>
      ))}
      {swarmPreflight?.isCompatible && swarmPreflight.issues.length === 0 && (
        <AlertMessage type="success" title="Swarm compatible">
          No compatibility issues were found.
        </AlertMessage>
      )}
      {original.filesPending && !bindingNotice && (
        <AlertMessage type="info" title="File changes pending">
          Apply the entire Stack to deploy the saved files to all affected services.
        </AlertMessage>
      )}
      {conflict && !isPending && (
        <AlertMessage type="warning" title="Stack changed">
          The Stack changed while you were editing. Copy your edits, then reset the form to load the latest version.
        </AlertMessage>
      )}
      {waitingForBaseline && fileSetId && !fileError && (
        <div role="status" className="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2 className="size-4 animate-spin" aria-hidden="true" />
          Loading Stack files…
        </div>
      )}
      {fileSetId && fileError && (
        <AlertMessage type="error" title="Files unavailable">
          Attached files could not be loaded.
        </AlertMessage>
      )}
      {fileDraftStatus !== 'restoring' && incomplete.length > 0 && (
        <AlertMessage type="warning" title="File contents needed">
          Couldn’t recover the unsaved contents of {incomplete.map((f) => f.path).join(', ')}. Open each file to restore
          a saved version if available, re-enter its contents, or remove it.
        </AlertMessage>
      )}
      <FormShell
        showValidationLink={mode === 'edit'}
        pendingChanges={!!update.files}
        mode={mode}
        schema={schema}
        original={formOriginal}
        update={formUpdate}
        setUpdate={setFormUpdate}
        preparePreview={(value) => (value.files ? { ...value, files: value.files.map(withoutDraftId) } : value)}
        normalizeUpdate={(patch) => {
          if (!('files' in patch)) return patch;
          // Restored drafts can contain a redundant file list and its version guard.
          if (patch.files && ((fileSetId && !attachments) || !sameWorkloadFiles(patch.files, savedFiles))) return patch;
          const { files: _files, rowVersion: _version, ...rest } = patch;
          return rest;
        }}
        onReset={() => {
          composeEdited.current = false;
          clearFiles();
          setFileEpoch((n) => n + 1);
          setFormUpdate({});
        }}
        onSave={async (value) => {
          const { files: _files, hostPath: _hostPath, ...payload } = value;
          await handleSave(payload);
          clearFiles();
          setFileEpoch((n) => n + 1);
        }}
        pending={isPending || isSwarmPreflightPending}
        disabled={disabled}
        saveDisabled={
          (currentStackSource === StackSource.Host && !eligibleReview) ||
          incomplete.length > 0 ||
          conflict ||
          (!!update.files && (!!fileError || !!loadingFiles)) ||
          (!!duplicateFrom && (isDuplicateDraftLoading || !duplicateDraft)) ||
          (isComposeImport &&
            (isImportDraftLoading ||
              isImportValidationPending ||
              !!hostComparison ||
              !importDraft ||
              hasRuntimeImportBlocker))
        }
        saveLabel={
          currentStackSource === StackSource.Host && !isComposeImport
            ? 'Link Stack'
            : isComposeImport
              ? isNativeSwarmImport
                ? 'Import Stack'
                : 'Import Project'
              : duplicateFrom
                ? 'Review & create'
                : undefined
        }
        confirmSave={
          duplicateFrom
            ? async (payload) => (await confirmSave(payload)) && copyReview.confirmSave(payload)
            : isComposeImport || isSwarmStack
              ? confirmSave
              : undefined
        }
        draftKey={duplicateFrom || waitingForBaseline ? undefined : formDraftKey}
        draftStorage={draftStorage}
        draftVersion={id ? JSON.stringify([1, canWriteFiles, canReadEnv, canWriteEnv, canReveal]) : 1}
      />
      {copyReview.review}
      <ActionWithDialog
        renderTrigger={false}
        open={importConfirmationOpen}
        onOpenChange={(open) => !open && resolveImportConfirmation(false)}
        name={importProject ?? ''}
        title="Import"
        icon={<FolderInput className="h-4 w-4" />}
        disabled={!importProject}
        onClick={() => resolveImportConfirmation(true)}
        description={
          <>
            {currentStackSource === StackSource.Host ? (
              <span className="flex max-h-[50vh] flex-col gap-2 overflow-auto text-left">
                {importValidation?.issues.map((issue) => (
                  <span className="break-all" key={issue.message}>
                    {issue.message}
                  </span>
                ))}
                {importValidation?.services
                  .filter((service) => !Number(service.runtimeContainerCount))
                  .map((service) => (
                    <span key={service.name}>{service.name} · Only in source</span>
                  ))}
              </span>
            ) : (
              <>
                Citadel will start managing the existing{' '}
                {isNativeSwarmImport ? 'Docker Stack Services' : 'project containers'} as one Stack. Docker will not be
                changed now. Future Apply operations will use the reviewed{' '}
                {currentStackSource === StackSource.Git ? 'Git' : 'Web Editor'} source.
                {!isNativeSwarmImport && isSwarmStack
                  ? ' On first Apply, Citadel will stop the Compose project without deleting its volumes and deploy it through Docker Swarm.'
                  : ''}
              </>
            )}
          </>
        }
      />
    </div>
  );
};
