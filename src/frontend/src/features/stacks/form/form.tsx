import { canSelectHostPlatform } from '../host-platforms';
import { CitadelIcons } from '@/lib/icons';
import { Files, Folder, FolderGit2, FolderInput, KeyRound, Loader2 } from 'lucide-react';
import {
  normalizeGitPath,
  shortSha,
  validateGitPath,
  validateGitPathList,
  validateGitPathItem,
  validateCommitSha,
  duplicatePathMessage,
  validateDiscoveredPathList,
  validateGitDiscoveredPathItem,
  GitBranchField,
  useStackGitRevision,
  GitPathDiscovery,
} from './git-source-fields';
import { HostDraftPreview } from './host-editor';
import { hostFromPath, savedStackSpec } from '@/lib/compose-files';
import { type HostReview, useHostSelection } from './host-selection';
import { canRevealStackFiles, useStackFileAccess } from './hooks/useStackFileAccess';
import { sopsDraft, useSopsReview } from './hooks/useSopsReview';
import { SopsPanel } from './sops';
import { deploymentFields } from './deployment-fields';
import { getDeployedStackCommit } from '../update-status';
import { StackBuildImageBindingsField, validateStackBuildImageBindings } from './build-image-bindings';
import { resourceDetails } from '@/components/custom/resource-details';
import { sameWorkloadFiles, useWorkloadDraft } from '@/lib/use-workload-draft';
import { fileForSave } from '@/lib/file-bindings';
import { StackFiles, FileDraftNotice } from '@/components/custom/workload-files';
import type { StackFileView } from '@/api/generated/api.types';
import standaloneStarter from './standalone-starter.yaml?raw';
import swarmStarter from './swarm-starter.yaml?raw';
import { useConfigurationCopyReview } from '@/components/custom/use-configuration-copy-review';
import { draftFile, useFileDraft, withoutDraftId } from './file-draft';
import { StackDraftPreview, previewSettings } from './draft-preview';
import { useFormDraftKey } from '@/lib/form-drafts';
import {
  HostSelection,
  PlatformView,
  StackConfigView,
  CreateStackInput,
  PatchStackInput,
  LookupResourceType,
  StackUpdateBehavior,
  StackSource,
  StackDriftMode,
  GitComposeProjectCandidate,
  AuthorizedProject,
  LicenseCapability,
  StackAdoptionIssue,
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
  areValuesEqual,
  formEditorClass,
  FormShell,
  type FieldChange,
  defineField,
  defineGroupField,
  defineRowField,
  defineSection,
  FieldInput,
  ItemSelector,
} from '@/components/custom/form-builder';
import { useState, useMemo, useEffect, useCallback, useRef } from 'react';
import { useWorkloadReconciliation } from '@/hooks/useWorkloadReconciliation';
import type { StackSnapshot } from './hooks/useStackGroup';
import { useMutate, useRead, useSaveResource } from '@/lib/hooks';
import { useLocation, useNavigationType, useParams, useSearchParams } from 'react-router';
import { ResourceSelectorField } from '@/components/custom/common';
import type { editor as Monaco } from 'monaco-editor';
import { MonacoEditor, MonacoToArrayEditor } from '@/lib/monaco';
import { WebhookConfigField } from '@/components/custom/webhook-config-field';
import { Switch } from '@/components/ui/switch';
import { toast } from 'sonner';
import { AlertMessage } from '@/components/custom/alert-message';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { getDriftModePreset } from './drift-policy';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { GitRepositoryCompareAction } from '@/features/git-repos/browser/compare-dialog';
import { GitRepositoryBrowseAction } from '@/features/git-repos/browser/browser-dialog';
import { getSwarmComposeDiagnostics } from './swarm-compose-diagnostics';

const update_behaviors = {
  [StackUpdateBehavior.Disabled]: {
    label: 'Disabled',
    description: 'Do not check for updates automatically. Manual checks remain available.',
  },
  [StackUpdateBehavior.Notify]: {
    label: 'Notify Only',
    description: 'Report new image or Git source updates, but do not redeploy.',
  },
  [StackUpdateBehavior.ServiceAutoDeploy]: {
    label: 'Auto Deploy Services',
    description: 'Redeploy only services whose images have changed. Available for Standalone Web Editor stacks.',
  },
  [StackUpdateBehavior.StackAutoDeploy]: {
    label: 'Auto Deploy Stack',
    description: 'Redeploy the entire stack when image or Git source updates are found.',
  },
};

const stack_source = {
  [StackSource.WebEditor]: {
    label: 'Web Editor',
    description: 'Define and manage the stack configuration directly in the web editor.',
  },
  [StackSource.Git]: {
    label: 'Git',
    description: 'Sync the stack configuration from a Git repository and track changes through version control.',
  },
  [StackSource.Host]: {
    label: 'Host files',
    description: 'Create or manage a Compose project on a Linux Standalone Docker host.',
  },
};

// FormBuilder only receives the draft-safe representation. The full files
// stay in the editor until the private save request.
export type StackInput = (Omit<CreateStackInput, 'newHostFiles'> | PatchStackInput) & {
  files?: StackFileView[];
  hostDraftId?: string;
  rowVersion?: number | null;
};

const EMPTY_STACK_CONFIG = {} as StackConfigView;
const EMPTY_COMPOSE_PROJECTS: GitComposeProjectCandidate[] = [];
const EMPTY_RESOURCE_BINDING_LOOKUP: { name: string }[] = [];
const EMPTY_BUILD_PROJECTS: AuthorizedProject[] = [];

const blocksImport = (issue: StackAdoptionIssue) => issue.severity === 'Error';

const normalizeStackSpec = (spec: StackSpec, stackSource: StackSource): StackSpec => {
  const { $type, ...values } = spec;
  return {
    $type: $type ?? stackSource,
    ...values,
  } as StackSpec;
};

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
  const [searchParams] = useSearchParams();
  const duplicateFrom = mode === 'add' ? searchParams.get('duplicateFrom') : null;
  const importPlatform = mode === 'add' ? searchParams.get('importPlatform') : null;
  const importProject = mode === 'add' ? searchParams.get('importProject') : null;
  const requestedImportKind = mode === 'add' ? searchParams.get('importKind') : null;
  const importKind =
    requestedImportKind === StackImportKind.ComposeProject || requestedImportKind === StackImportKind.SwarmStack
      ? requestedImportKind
      : undefined;
  const isComposeImport = !!importPlatform && !!importProject;
  const duplicateDraftLoadedRef = useRef<string | null>(null);
  const importDraftLoadedRef = useRef<string | null>(null);
  const validatedImportFingerprintRef = useRef<string | null>(null);
  const importConfirmationResolver = useRef<((confirmed: boolean) => void) | null>(null);
  const importSensitiveEnvironmentAsSecretsRef = useRef(true);
  const canImportSensitiveEnvironmentValuesRef = useRef(false);
  const [importConfirmationOpen, setImportConfirmationOpen] = useState(false);
  const [importValidation, setImportValidation] = useState<ComposeProjectImportValidation | null>(null);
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
  const { mutateAsync: importComposeProject } = useMutate('importComposeProject');
  const { mutateAsync: validateComposeProjectImportDraft, isPending: isImportValidationPending } = useMutate(
    'validateComposeProjectImportDraft',
  );
  const { mutateAsync: updateStack, savePrivate: updateWithFiles } = useMutate('updateStack', {
    meta: { suppressErrorToast: true },
  });
  const { mutateAsync: preflightSwarmStack, isPending: isSwarmPreflightPending } = useMutate('preflightSwarmStack');
  const { data: stackCfg } = useRead('getStackConfig', { stackId: id });
  const { data: buildProjectsData, isFetching: buildProjectsLoading } = useRead('listBuildProjects');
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
  const { data: stackViewData, dataUpdatedAt } = useRead<'getStack', StackSnapshot>(
    'getStack',
    { stackId: id },
    { enabled: false },
  );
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
  const hasRuntimeImportBlocker = importDraft?.issues.some(blocksImport);
  const formDraftKey = isComposeImport
    ? `stack:import:${importPlatform}:${importProject}:${importKind ?? 'auto'}`
    : duplicateFrom
      ? `stack:duplicate:${duplicateFrom}`
      : `stack:${id ?? 'new'}`;
  const { state } = useLocation();
  const navigationType = useNavigationType();
  const scope = useFormDraftKey(formDraftKey);
  const hostReview: HostReview | undefined =
    mode === 'add' && !duplicateFrom && !isComposeImport && scope && state?.hostReview?.scope === scope
      ? state.hostReview
      : undefined;
  const scopedDraftKey = hostReview ? undefined : scope;
  const stackView = stackViewData?.data;
  const hasCopiedStorage = mode === 'edit' && stackView?.hasCopiedStorage === true;
  const canMoveDraftPlatform =
    mode === 'add' ||
    (stackView?.stackSource !== StackSource.Host &&
      stackView?.status === StackReleaseStatus.Created &&
      !stackView.source &&
      !hasCopiedStorage);
  const { data: platformsData } = useRead('listPlatforms', undefined, { enabled: canMoveDraftPlatform });
  const latest = resource ?? EMPTY_STACK_CONFIG;
  const [fileEpoch, setFileEpoch] = useState(0);
  const latestSetId = latest.spec?.fileSetId;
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
  const canReveal = canRevealStackFiles(stackView);
  const fileScope = JSON.stringify([formDraftKey, scopedDraftKey, canWriteFiles, canReadEnv, canWriteEnv, canReveal]);
  const {
    files: draftFiles,
    host: hostDraft,
    editHost,
    edit: editFiles,
    clear: clearFiles,
    status: fileDraftStatus,
    draftStorage,
    scopeChanged,
    accessGeneration,
  } = useFileDraft(scopedDraftKey, fileScope, update.files, update.hostDraftId);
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
  const fileSetId = original.spec?.fileSetId;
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
  const formOriginal = useMemo(() => {
    // Registry and host observations must not invalidate an unsaved draft.
    const { stackUpdateState: _updates, ...settings } = normalizeDisabledWebhook(original);
    return {
      ...settings,
      ...(settings.spec?.$type === 'Host' && { spec: savedStackSpec(settings.spec), filesPending: undefined }),
      ...(importedPlatformId && { platformId: importedPlatformId }),
      ...(savedFiles.length && { files: savedFiles.map(draftFile) }),
    };
  }, [importedPlatformId, original, savedFiles]);
  const currentStackSource = (update as Partial<CreateStackInput>).stackSource ?? original.stackSource;
  const updatesEnabled =
    (update.spec?.updateBehavior ?? original.spec?.updateBehavior ?? StackUpdateBehavior.Disabled) !==
    StackUpdateBehavior.Disabled;
  const isHost = currentStackSource === StackSource.Host;
  const requiresImageRegistry = (currentStackSource === StackSource.WebEditor || isHost) && updatesEnabled;
  const currentPlatformId = importedPlatformId ?? (update as Partial<StackInput>).platformId ?? original.platformId;
  const stackPlatforms = useMemo(
    () =>
      (platformsData?.data.platforms ?? []).filter(
        (platform) => platform.type === PlatformType.Docker || platform.type === PlatformType.DockerSwarm,
      ),
    [platformsData?.data.platforms],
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
  const {
    admin,
    personalAccount,
    canCreateHost,
    hostWrite,
    canManageSops: fileAccess,
  } = useStackFileAccess({
    platformId: currentPlatformId,
    isHost,
    existing: !!id,
    writable: id ? canWriteFiles && canReveal : !readOnly,
  });
  const hostPlatforms = useMemo(
    () => selectablePlatforms.filter((platform) => canSelectHostPlatform(platform, admin)),
    [admin, selectablePlatforms],
  );
  const hasHostPlatform = currentPlatformId
    ? hostPlatforms.some((platform) => platform.id === currentPlatformId)
    : admin || hostPlatforms.length > 0;
  // Only an administrator may retarget an existing link. File edits use
  // the platform grant and the linked Stack's own file permissions.
  const hostAllowed = !isSwarmStack && (id ? personalAccount && admin : canCreateHost && hasHostPlatform);
  // Keep the suggested display name separate from the Compose project override.
  // The fresh preview can update the suggestion until the operator edits it.
  const suggestedHostName = useRef<string>(undefined);
  const suggestedReview = useRef(false);
  useEffect(() => {
    if (
      !hostReview ||
      suggestedReview.current ||
      !hostAllowed ||
      !personalAccount ||
      !hostPlatforms.some((platform) => platform.id === hostReview.platformId)
    )
      return;
    suggestedReview.current = true;
    const { directory, composePaths, platformId, project } = hostReview;
    suggestedHostName.current = project;
    setUpdate({
      name: project,
      platformId,
      stackSource: StackSource.Host,
      spec: {
        $type: 'Host',
        host: { ...hostFromPath(''), directory, composePaths },
        revision: '',
        destroyBeforeDeploy: false,
      },
    });
  }, [hostReview, hostAllowed, personalAccount, hostPlatforms]);
  const savedHost = original.spec?.$type === 'Host' ? original.spec.host : undefined;
  const { sourceEdited, mappingChanged, aliases } = useMemo(
    () => sopsDraft(original.spec, update.spec),
    [original.spec, update.spec],
  );
  const pendingProtection = !!id && mappingChanged;
  const pendingHostProtection = isHost && pendingProtection;
  const selectedHost = useMemo<HostSelection>(() => {
    const draft = (update.spec?.$type === 'Host' && update.spec.host) || savedHost || hostFromPath('');
    return {
      ...draft,
      target: savedHost?.target || draft.target,
      sopsFiles: aliases,
    };
  }, [update.spec, savedHost, aliases]);
  const hostAccess = id ? hostWrite && canWriteEnv && canReveal : hostAllowed;
  const hadHostAccess = useRef(false);
  useEffect(() => {
    if (hadHostAccess.current && !hostAccess && hostDraft && scopedDraftKey) {
      draftStorage?.removeItem(scopedDraftKey);
      clearFiles();
      setUpdate(({ hostDraftId: _id, ...settings }) => settings);
    }
    hadHostAccess.current = hostAccess;
  }, [hostAccess, hostDraft, scopedDraftKey, draftStorage, clearFiles]);
  const hostDraftMissing = !!update.hostDraftId && fileDraftStatus === 'missing';
  const host = useHostSelection({
    draft: hostAccess ? hostDraft : undefined,
    editHost,
    restoring: !!update.hostDraftId && fileDraftStatus === 'restoring',
    stackId: id,
    admin,
    platformId: isHost ? (currentPlatformId ?? undefined) : undefined,
    rowVersion: version,
    host: selectedHost,
    review: navigationType === 'PUSH' ? hostReview : undefined,
    saved: savedHost,
    protectedFiles: original.spec?.sops?.files,
    pendingProtection: pendingHostProtection,
    project: importProject || update.spec?.projectName || original.spec?.projectName,
    selectable: !!isHost && !!hostAllowed && !disabled,
    writable: hostWrite && canWriteEnv && canReveal && !disabled && !conflict,
    canView: id ? canWriteFiles && canReveal : hostAllowed,
    // A silent token renewal must not discard unsaved Host files. Reuse the
    // file draft's session and permission boundary without exposing its key.
    access: JSON.stringify([accessGeneration, admin, hostAllowed, hostWrite]),
    lookup: resourceBindingLookupData?.data,
    updatedAt: stackViewData?.hostFilesUpdatedAt ?? dataUpdatedAt,
    importing: isComposeImport && isHost,
    suggestName: (name) => {
      const last = suggestedHostName.current;
      if (update.name && update.name !== last) return;
      suggestedHostName.current = name;
      setUpdate((previous) => (previous.name && previous.name !== last ? previous : { ...previous, name }));
    },
  });
  const needsHostImport = isHost && host.needsImport;
  // A loaded Host selection already identifies the project. Keep its file
  // revision and form draft intact while using the normal import checks.
  const importing = isComposeImport || needsHostImport;
  const targetPlatform = needsHostImport ? currentPlatformId : importPlatform;
  const targetProject = needsHostImport ? host.project : importProject;
  const targetKind = needsHostImport ? StackImportKind.ComposeProject : importDraft?.importKind;
  if (isHost && !host.revision && importValidation) setImportValidation(null);
  const reviewedSpec = useCallback(
    (spec: StackSpec): StackSpec =>
      isHost && (host.revision || host.newSelection)
        ? {
            ...spec,
            $type: 'Host',
            host: host.newSelection ?? selectedHost,
            projectName: host.project,
            revision: host.revision ?? '',
          }
        : isHost && savedHost && spec.$type === 'Host' && (pendingHostProtection || spec.sops)
          ? {
              ...spec,
              host: selectedHost,
              revision: pendingHostProtection ? (host.snapshot?.revision ?? '') : spec.revision,
            }
          : spec,
    [
      host.project,
      host.revision,
      host.newSelection,
      host.snapshot?.revision,
      isHost,
      savedHost,
      selectedHost,
      pendingHostProtection,
    ],
  );
  const composeEdited = useRef(false);
  const starter = isSwarmStack ? swarmStarter : standaloneStarter;
  const formUpdate = useMemo(() => {
    const draft = normalizeDisabledWebhook(update);
    if (needsHostImport && draft.spec?.$type === 'Host') {
      return {
        ...draft,
        driftPolicy: getDriftModePreset(StackDriftMode.DetectOnly),
        spec: { ...draft.spec, destroyBeforeDeploy: false },
      };
    }
    if (
      mode === 'add' &&
      currentStackSource === StackSource.WebEditor &&
      draft.spec?.$type !== 'Git' &&
      draft.spec?.$type !== 'Host' &&
      draft.spec?.composeFile == null
    ) {
      return { ...draft, spec: { ...draft.spec, $type: 'WebEditor' as const, composeFile: starter } };
    }
    return draft;
  }, [update, mode, currentStackSource, starter, needsHostImport]);
  const boundBuildServices = useMemo(
    () =>
      (
        (formUpdate.spec as StackSpec | undefined)?.buildImageBindings ??
        (formOriginal.spec as StackSpec | undefined)?.buildImageBindings ??
        []
      ).map((binding) => binding.serviceName),
    [formOriginal.spec, formUpdate.spec],
  );
  const savedGit = original.spec?.$type === 'Git' ? original.spec : undefined;
  const currentGitRepoId = update.spec?.gitRepoId ?? savedGit?.gitRepoId;
  const currentGitBranch = update.spec?.branch ?? savedGit?.branch;
  // An explicit null clears the saved rollback pin.
  const currentPinnedCommit = update.spec && 'commitSha' in update.spec ? update.spec.commitSha : savedGit?.commitSha;
  const { data: gitRepositoryData, isFetching: isGitRepositoryLoading } = useRead(
    'getGitRepository',
    { id: currentGitRepoId ?? '' },
    { enabled: currentStackSource === StackSource.Git && !!currentGitRepoId },
  );
  const currentGitRepository = gitRepositoryData?.data;
  const { refs: gitRefs, commit: synchronizedCommit } = useStackGitRevision(
    currentGitRepoId,
    currentGitBranch,
    currentPinnedCommit,
    currentStackSource === StackSource.Git,
  );
  const deployedCommit =
    currentGitRepository && stackView?.source?.gitRepositoryId === currentGitRepository.id
      ? getDeployedStackCommit(stackView)
      : undefined;
  const [composePathsEditor, setComposePathsEditor] = useState<Monaco.IStandaloneCodeEditor>();
  const [envPathsEditor, setEnvPathsEditor] = useState<Monaco.IStandaloneCodeEditor>();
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
  const buildProjects = buildProjectsData?.data.projects ?? EMPTY_BUILD_PROJECTS;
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
  const licensedUpdateBehaviors = useMemo(
    () => ({
      ...update_behaviors,
      [StackUpdateBehavior.ServiceAutoDeploy]: {
        ...update_behaviors[StackUpdateBehavior.ServiceAutoDeploy],
        label: 'Auto Deploy Services',
        disabled: isSwarmStack || currentStackSource !== StackSource.WebEditor || !automaticUpdatesEnabled,
        description:
          isSwarmStack || currentStackSource !== StackSource.WebEditor
            ? 'Service-only updates require a Standalone Web Editor stack. Use Auto Deploy Stack instead.'
            : update_behaviors[StackUpdateBehavior.ServiceAutoDeploy].description,
        requiredLicense: !automaticUpdatesEnabled ? ('Team' as const) : undefined,
      },
      [StackUpdateBehavior.StackAutoDeploy]: {
        ...update_behaviors[StackUpdateBehavior.StackAutoDeploy],
        label: 'Auto Deploy Stack',
        disabled: !automaticUpdatesEnabled,
        requiredLicense: !automaticUpdatesEnabled ? ('Team' as const) : undefined,
      },
    }),
    [automaticUpdatesEnabled, isSwarmStack, currentStackSource],
  );
  useEffect(() => {
    if (!duplicateFrom || !duplicateDraft?.draft || duplicateDraftLoadedRef.current === duplicateFrom) return;

    duplicateDraftLoadedRef.current = duplicateFrom;
    setUpdate(duplicateDraft.draft as Partial<StackInput>);
  }, [duplicateFrom, duplicateDraft?.draft]);

  useEffect(() => {
    if (!isComposeImport || !importDraft?.draft) return;

    const draftId = `${importPlatform}:${importProject}`;
    if (importDraftLoadedRef.current === draftId) return;

    importDraftLoadedRef.current = draftId;
    setUpdate(importDraft.draft as Partial<StackInput>);
  }, [isComposeImport, importDraft?.draft, importPlatform, importProject]);

  const setFormUpdate = useCallback(
    (value: Parameters<typeof setUpdate>[0]) => {
      setSwarmPreflight(null);
      setUpdate((previous) => {
        const changed = typeof value === 'function' ? value(previous) : value;
        const next = importedPlatformId ? { ...changed, platformId: importedPlatformId } : changed;
        if (!isComposeImport || !importProject) return next;

        const source = (next as Partial<CreateStackInput>).stackSource;
        if (!source) return next;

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
          driftPolicy: getDriftModePreset(isSwarmStack ? StackDriftMode.Disabled : StackDriftMode.DetectOnly),
        };
      });
    },
    [importProject, isComposeImport, importedPlatformId, isSwarmStack],
  );

  useEffect(() => {
    if (metadataChanged && scopedDraftKey) localStorage.removeItem(scopedDraftKey);
  }, [metadataChanged, scopedDraftKey]);

  const hostFields = isHost ? host : undefined;
  const savedEnvPaths: string[] = savedGit?.composeEnvFilesFromRepo?.length
    ? savedGit.composeEnvFilesFromRepo
    : (savedGit?.additionalEnvFileFromRepo ?? []);
  const canManageSops = fileAccess && (!!id || !isHost || hostAllowed);
  const sops = useSopsReview({
    platformId: currentPlatformId,
    stackId: id,
    mode: importing ? 'import' : 'files',
    sourceEdited,
    rowVersion: version,
    spec: reviewedSpec({ ...original.spec, ...formUpdate.spec, $type: currentStackSource } as StackSpec),
    commit: synchronizedCommit,
    files: draftFiles,
    host: hostFields?.snapshot,
    reselect: host.reselect,
    appliedGitCommit:
      stackView?.hasApplied &&
      !stackView.hasPendingDesiredChanges &&
      stackView.source?.branch === currentGitBranch &&
      savedEnvPaths.every((path) => discoveredEnvFilePaths.includes(normalizeGitPath(path)))
        ? deployedCommit
        : undefined,
    editingHost: isHost && host.editor.pendingChanges,
    canMap: !isHost || !id || admin,
    previouslyProtected: !!original.spec?.sops?.approval,
    moving: !!id && original.platformId !== currentPlatformId,
    access: accessGeneration,
    permitted: canManageSops,
    disabled: !!disabled || conflict || !!fileError || fileDraftStatus === 'restoring',
  });
  const { withEncryptedFiles } = sops;
  const { save: handleSave, isPending } = useSaveResource<StackInput, any>({
    mode,
    basePath: 'stacks',
    entityName: 'Stack',
    onCreate: (payload) => {
      const createPayload = payload as CreateStackInput;
      const normalizedPayload = {
        ...createPayload,
        spec: normalizeStackSpec(withEncryptedFiles(reviewedSpec(createPayload.spec)), createPayload.stackSource),
      };

      if (importing) {
        const previewFingerprint = validatedImportFingerprintRef.current;
        if (!targetPlatform || !targetProject || !targetKind || !previewFingerprint) {
          return Promise.reject(new Error('Validate the Compose source before importing it.'));
        }

        const importPayload: ImportRequest = {
          name: normalizedPayload.name,
          description: normalizedPayload.description,
          stackSource: normalizedPayload.stackSource,
          spec: normalizedPayload.spec,
          previewFingerprint,
          tagIds: normalizedPayload.tagIds,
          importKind: targetKind,
          importSensitiveEnvironmentAsSecrets:
            !isHost &&
            !isNativeSwarmImport &&
            canImportSensitiveEnvironmentValuesRef.current &&
            importSensitiveEnvironmentAsSecretsRef.current,
        };
        return importComposeProject({
          platformId: targetPlatform,
          projectName: targetProject,
          data: importPayload,
        });
      }

      if (isHost && host.newHostFiles)
        return createWithFiles({ data: { ...normalizedPayload, newHostFiles: host.newHostFiles } });
      if (update.files)
        return createWithFiles({
          data: { ...normalizedPayload, spec: { ...normalizedPayload.spec, files: files.map(fileForSave) } },
        });
      return createStack({ data: normalizedPayload });
    },
    onUpdate: async (payload) => {
      if (!id) throw new Error('A Stack ID is required to update this Stack.');
      if (conflict) throw new Error('The Stack changed. Reset the form before saving.');
      const data = toPatchStackInput(update, original);
      if (sops.unbound && (update.files || data.spec)) {
        data.spec = withEncryptedFiles(data.spec ?? ({ $type: currentStackSource } as StackSpec));
        if (data.spec.$type === 'Host' && host.snapshot) data.spec.revision = host.snapshot.revision;
      }
      if (data.spec && isHost) data.spec = reviewedSpec(data.spec);
      if (isHost && host.editor.pendingChanges) {
        // A reverted field can still be present in the patch. Match the settings preview.
        const settings =
          Object.keys(data).length && !areValuesEqual(payload, formOriginal)
            ? { ...data, rowVersion: original.rowVersion }
            : undefined;
        return host.editor.save(settings);
      }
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

  const resolveImportConfirmation = useCallback((confirmed: boolean) => {
    const resolver = importConfirmationResolver.current;
    importConfirmationResolver.current = null;
    setImportConfirmationOpen(false);
    resolver?.(confirmed);
  }, []);
  const confirmComposeImport = useCallback(
    async (payload: StackInput) => {
      if (!targetPlatform || !targetProject || !targetKind) return false;

      const createPayload = payload as CreateStackInput;
      const response = await validateComposeProjectImportDraft({
        platformId: targetPlatform,
        projectName: targetProject,
        data: {
          name: createPayload.name,
          stackSource: createPayload.stackSource,
          spec: reviewedSpec(createPayload.spec),
          importKind: targetKind,
        },
      });
      const validation = response.data;
      setImportValidation(validation);
      canImportSensitiveEnvironmentValuesRef.current = validation.canImportSensitiveEnvironmentValues;
      validatedImportFingerprintRef.current = null;
      if (validation.issues.some(blocksImport)) {
        toast.error('The selected source does not match the existing Compose project.');
        return false;
      }

      validatedImportFingerprintRef.current = validation.previewFingerprint;
      return new Promise<boolean>((resolve) => {
        importConfirmationResolver.current = resolve;
        setImportConfirmationOpen(true);
      });
    },
    [targetKind, targetPlatform, targetProject, validateComposeProjectImportDraft, reviewedSpec],
  );

  const confirmSave = useCallback(
    async (payload: StackInput) => {
      if (importing) return confirmComposeImport(payload);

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
          spec: normalizeStackSpec(withEncryptedFiles(payload.spec), payload.stackSource ?? original.stackSource),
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
      withEncryptedFiles,
      importing,
      lockedPlatformType,
      original.name,
      original.platformId,
      original.stackSource,
      preflightSwarmStack,
      stackPlatforms,
      swarmPreflight,
    ],
  );

  const platformLockedBySops =
    (original.spec?.$type === 'WebEditor' && !!original.spec.sops) ||
    (!!id && !sops.attachments.moving && (pendingProtection || sops.hasEncryptedUploads));
  const changeFiles = useCallback(
    (set: FieldChange<StackInput>) => (next: StackFileView[]) => {
      // Compare before masking. Different private edits can have the same browser draft.
      const changed = !sameWorkloadFiles(next, savedFiles);
      set({
        files: editFiles(changed ? next : undefined),
        ...(id && { rowVersion: fileVersion }),
        ...sops.removedFiles(files, next),
      });
    },
    [editFiles, fileVersion, id, savedFiles, files, sops],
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
                  disabled:
                    isComposeImport ||
                    hostFields?.dirty ||
                    platformLockedBySops ||
                    (!!original.spec?.sops && !canManageSops),
                  inlineDescription: true,
                  description: platformLockedBySops
                    ? original.spec?.$type === 'WebEditor' && original.spec.sops
                      ? 'Remove SOPS attachments before changing the platform.'
                      : 'Save or reset SOPS changes before changing the platform.'
                    : lockedPlatformType
                      ? `Select another ${lockedPlatformType === PlatformType.DockerSwarm ? 'Docker Swarm' : 'Docker Standalone'} platform.`
                      : 'The platform type (Standalone or Swarm) is fixed after creation.',
                  render: (value, set) => (
                    <ResourceSelectorField<PlatformView>
                      sourceType={LookupResourceType.Stack}
                      targetType={LookupResourceType.Platform}
                      selected={importedPlatformSelection ?? value}
                      items={isHost ? hostPlatforms : selectablePlatforms}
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
                            ...(swarm && { driftPolicy: getDriftModePreset(StackDriftMode.Disabled) }),
                            ...((swarm || replaceStarter || spec?.sops || original.spec?.sops) && {
                              spec: {
                                ...spec,
                                ...((spec?.sops || original.spec?.sops) &&
                                  currentStackSource !== 'Git' && { sops: null }),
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
                  description: currentStackSource
                    ? 'The stack source is fixed once chosen.'
                    : 'Select where the stack configuration is managed.',
                  required: true,
                  disabled: !!currentStackSource,
                  validate: (v) => (!v ? 'Source is required' : null),
                  render: (val, set) => {
                    return (
                      <ItemSelector
                        collection={{
                          ...stack_source,
                          [StackSource.Host]: { ...stack_source.Host, disabled: !hostAllowed },
                        }}
                        value={val}
                        disabled={disabled || !!currentStackSource}
                        onChange={(v: StackSource) =>
                          set((previous) => ({
                            stackSource: v,
                            spec:
                              v === StackSource.Host
                                ? {
                                    $type: 'Host',
                                    host: hostFromPath(''),
                                    revision: '',
                                    destroyBeforeDeploy: false,
                                  }
                                : normalizeStackSpec((previous.spec ?? {}) as StackSpec, v),
                          }))
                        }
                      />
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
                  items: [
                    defineRowField<StackInput>({
                      id: 'git_repository_branch',
                      fields: [
                        defineField<StackInput, 'spec.gitRepoId'>({
                          key: 'spec.gitRepoId',
                          label: 'Git Repository',
                          required: true,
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
                                      ...((prev.spec?.sops || original.spec?.sops) && { sops: null }),
                                      branch: undefined,
                                    } as any,
                                  }))
                                }
                                placeholder="Select Git Repository"
                                disabled={!!original.spec?.sops && !canManageSops}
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
                      ],
                    }),
                    defineField<StackInput, 'spec.commitSha'>({
                      key: 'spec.commitSha',
                      label: 'Pin Commit SHA',
                      inlineDescription: true,
                      description: currentPinnedCommit
                        ? 'Clear the pin to resume branch updates and push webhooks.'
                        : 'Pauses branch updates and push webhooks.',
                      validate: validateCommitSha,
                      render: (value, set) => (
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
                          placeholder="Optional full commit SHA"
                        />
                      ),
                    }),
                    defineRowField<StackInput>({
                      id: 'git_files',
                      fields: [
                        defineField<StackInput, 'spec.composePaths'>({
                          key: 'spec.composePaths',
                          label: 'Compose Paths',
                          required: true,
                          labelSuffix: (
                            <GitPathDiscovery
                              canDiscover={canDiscoverGitPaths}
                              editor={composePathsEditor}
                              discoveredPaths={discoveredComposePaths}
                              discoveryReady={gitComposeDiscoveryReady}
                              discovering={isDiscoveringGitPaths}
                              discoveryError={gitComposeDiscoveryError}
                              title="Discover Compose paths"
                              emptyMessage="No Compose files found on this branch."
                              disabled={disabled}
                              onRefresh={refreshGitComposeDiscovery}
                            />
                          ),
                          description: 'Paths from the repository root, one per line. List overrides last.',
                          validate: (v) =>
                            validateGitPathList(v, { required: true, requireFile: true }) ??
                            validateDiscoveredPathList(
                              v,
                              discoveredComposePaths,
                              gitComposeDiscoveryReady,
                              'compose files',
                            ),
                          render: (value, set) => (
                            <MonacoToArrayEditor
                              className={formEditorClass}
                              minHeight={68}
                              language="string_list"
                              unique
                              duplicateMessage={duplicatePathMessage}
                              helperText="# compose.yml"
                              value={value}
                              onEditor={setComposePathsEditor}
                              completionItems={discoveredComposePaths}
                              completionItemDetail="Discovered compose file"
                              validateItem={validateGitDiscoveredPathItem({
                                requireFile: true,
                                discoveredPaths: discoveredComposePaths,
                                discoveryReady: gitComposeDiscoveryReady,
                                label: 'compose files',
                              })}
                              readOnly={disabled}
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
                          labelSuffix: (
                            <GitPathDiscovery
                              canDiscover={canDiscoverGitPaths}
                              editor={envPathsEditor}
                              discoveredPaths={discoveredEnvFilePaths}
                              discoveryReady={gitComposeDiscoveryReady}
                              discovering={isDiscoveringGitPaths}
                              discoveryError={gitComposeDiscoveryError}
                              title="Discover environment files"
                              emptyMessage="No environment files found on this branch."
                              disabled={disabled}
                              onRefresh={refreshGitComposeDiscovery}
                            />
                          ),
                          description: 'Optional. Private project files and Bindings take precedence.',
                          validate: (v) =>
                            validateGitPathList(v, { requireFile: true }) ??
                            validateDiscoveredPathList(
                              v,
                              [...discoveredEnvFilePaths, ...sops.projectPaths],
                              gitComposeDiscoveryReady,
                              'env files',
                            ),
                          render: (value, set) => (
                            <MonacoToArrayEditor
                              className={formEditorClass}
                              minHeight={68}
                              language="string_list"
                              unique
                              duplicateMessage={duplicatePathMessage}
                              helperText="# .env"
                              value={value ?? (original.spec as any)?.additionalEnvFileFromRepo}
                              onEditor={setEnvPathsEditor}
                              completionItems={discoveredEnvFilePaths}
                              completionItemDetail="Discovered env file"
                              validateItem={validateGitDiscoveredPathItem({
                                requireFile: true,
                                discoveredPaths: [...discoveredEnvFilePaths, ...sops.projectPaths],
                                discoveryReady: gitComposeDiscoveryReady,
                                label: 'env files',
                              })}
                              readOnly={disabled}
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
                  ],
                }),
                defineField<StackInput, 'spec.fileSetId'>({
                  key: 'spec.fileSetId',
                  navigation: { icon: Files },
                  ignoreFormDisabled: true,
                  dirtyKey: 'files',
                  label: 'Files',
                  render: (_, set) => (
                    <div className="space-y-3">
                      {!isComposeImport && currentGitRepository && deployedCommit && (
                        <div className="flex flex-wrap items-center gap-2 text-sm">
                          <span className="text-muted-foreground max-sm:basis-full">Source files</span>
                          <GitRepositoryBrowseAction
                            resource={currentGitRepository}
                            branch={currentGitBranch}
                            commitSha={deployedCommit}
                            title={'Deployed · ' + shortSha(deployedCommit)}
                            className="max-w-none flex-none"
                          />
                          {synchronizedCommit && synchronizedCommit !== deployedCommit && (
                            <>
                              <GitRepositoryBrowseAction
                                resource={currentGitRepository}
                                branch={currentGitBranch}
                                commitSha={synchronizedCommit}
                                title={
                                  (currentPinnedCommit ? 'Pinned' : 'Latest') + ' · ' + shortSha(synchronizedCommit)
                                }
                                className="max-w-none flex-none"
                              />
                              <GitRepositoryCompareAction
                                repositoryId={currentGitRepository.id}
                                repositoryName={currentGitRepository.name}
                                baseCommitSha={deployedCommit}
                                headCommitSha={synchronizedCommit}
                              />
                            </>
                          )}
                        </div>
                      )}
                      <StackFiles
                        key={fileEpoch}
                        git
                        sops={{ ...sops.attachments, panel: <SopsPanel model={sops.panel} set={set} /> }}
                        {...fileProps}
                        change={changeFiles(set)}
                        directory={sops.directory}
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
                            sops={{ ...sops.attachments, panel: <SopsPanel model={sops.panel} set={set} /> }}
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

          ...(hostFields ? [defineGroupField<StackInput>(hostFields.files(sops))] : []),
          ...(currentStackSource
            ? [
                defineField<StackInput, 'spec.registryId'>({
                  key: 'spec.registryId',
                  navigation: { icon: CitadelIcons.Registry },
                  label: 'Container Registry',
                  required: requiresImageRegistry,
                  validate: (value) =>
                    requiresImageRegistry && !value
                      ? 'Select a container registry to enable image update notifications or automatic updates.'
                      : null,
                  inlineDescription: true,
                  description: 'Used to pull private images and check for updates.',
                  render: (val, set) => {
                    return (
                      <ResourceSelectorField
                        sourceType={LookupResourceType.Stack}
                        targetType={LookupResourceType.Registry}
                        sourceResourceId={id}
                        selected={val}
                        onSelect={(v: any) =>
                          set((prev) => ({
                            spec: {
                              ...prev.spec!,
                              registryId: v?.id ?? null,
                            },
                          }))
                        }
                        placeholder="Select Container Registry"
                      />
                    );
                  },
                }),
                defineField<StackInput, 'spec.buildImageBindings'>({
                  key: 'spec.buildImageBindings',
                  id: 'build_image_bindings',
                  navigation: { icon: CitadelIcons.Build },
                  label: 'Build Images',
                  inlineDescription: true,
                  description: 'Use the latest successful build as a Compose service’s image.',
                  validate: validateStackBuildImageBindings,
                  render: (value, set) => (
                    <StackBuildImageBindingsField
                      value={value}
                      projects={buildProjects}
                      isLoading={buildProjectsLoading}
                      disabled={disabled}
                      automatedOperationsEnabled={automatedOperationsEnabled}
                      duplicating={!!duplicateFrom}
                      onChange={(buildImageBindings) =>
                        set((prev) => ({
                          spec: {
                            ...prev.spec!,
                            buildImageBindings,
                          },
                        }))
                      }
                    />
                  ),
                }),
                defineField<StackInput, 'spec.updateBehavior'>({
                  key: 'spec.updateBehavior',
                  navigation: { icon: CitadelIcons.Updates, enabled: updatesEnabled },
                  label: 'Auto Update',
                  inlineDescription: true,
                  description:
                    stackView?.imported || importing
                      ? 'Choose Notify only for alerts. Automatic deployment starts after the first successful manual deploy.'
                      : currentStackSource === StackSource.Git
                        ? 'Choose how to handle Git and image updates.'
                        : 'Choose how to handle changes to service images.',
                  render: (value, set) => {
                    return (
                      <div className="flex flex-col gap-2">
                        <ItemSelector
                          collection={licensedUpdateBehaviors}
                          value={value}
                          disabled={disabled || !!duplicateFrom}
                          onChange={(updateBehavior: StackUpdateBehavior) => {
                            set((prev) => ({
                              spec: {
                                ...prev.spec!,
                                updateBehavior: updateBehavior,
                              },
                            }));
                          }}
                        />
                      </div>
                    );
                  },
                }),
              ]
            : []),
        ],
      }),
      ...(currentStackSource
        ? {
            Advanced: defineSection<StackInput>({
              title: 'Advanced',
              items: [
                defineGroupField<StackInput>({
                  id: 'compose-settings',
                  navigation: { icon: Folder },
                  label: 'Compose Settings',
                  items: [
                    ...(hostFields?.settings ?? []),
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
                    defineField<StackInput, 'spec.projectName'>({
                      key: 'spec.projectName',
                      label: 'Project name',
                      inlineDescription: true,
                      description: 'Override the default Compose project name.',
                      disabled: isComposeImport || (!!id && isHost),
                      render: (value, set) => (
                        <FieldInput
                          value={value}
                          onChange={(v) =>
                            set((prev) => ({
                              spec: {
                                ...prev.spec!,
                                projectName: v || null,
                              },
                            }))
                          }
                          id="spec.projectName"
                          className="scroll-mt-24"
                          placeholder={hostFields?.project || 'Optional project name'}
                        />
                      ),
                    }),
                  ],
                }),
                ...(currentStackSource === StackSource.Git
                  ? [
                      defineGroupField<StackInput>({
                        id: 'git_stack_paths',
                        navigation: { icon: FolderGit2 },
                        label: 'Git Source Paths',
                        title: 'Git Source Paths',
                        items: [
                          defineField<StackInput, 'spec.workingDirectory'>({
                            key: 'spec.workingDirectory',
                            label: 'Working Directory',
                            description: 'Defaults to the folder containing the first Compose file.',
                            validate: (v) => validateGitPath(v),
                            render: (value, set) => (
                              <FieldInput
                                value={value}
                                onChange={(v) =>
                                  set((prev) => ({
                                    spec: {
                                      ...(prev.spec as any),
                                      $type: 'Git',
                                      workingDirectory: v ? normalizeGitPath(v) : null,
                                    } as any,
                                  }))
                                }
                                placeholder="e.g. stacks/mystack"
                              />
                            ),
                          }),
                          defineField<StackInput, 'spec.watchPaths'>({
                            key: 'spec.watchPaths',
                            label: 'Watch Paths',
                            description:
                              'By default, Citadel watches the working directory, Compose files and Git env files.',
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
                        description:
                          stackView?.imported || importing
                            ? 'Pushes can trigger deployments after the first successful manual deploy.'
                            : 'Trigger a deploy from your Git provider when this branch receives a push.',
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
                      draftPolicy: formUpdate.driftPolicy,
                      originalPolicy: original.driftPolicy,
                      isComposeImport: importing,
                      imported: stackView?.imported,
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
      hostFields,
      platformLockedBySops,
      sops,
      canManageSops,
      hostPlatforms,
      hostAllowed,
      isHost,
      requiresImageRegistry,
      updatesEnabled,
      currentGitRepoId,
      currentGitBranch,
      currentPinnedCommit,
      currentGitRepository,
      isGitRepositoryLoading,
      original.driftPolicy,
      formUpdate.driftPolicy,
      stackView?.imported,
      importing,
      canDiscoverGitPaths,
      composePathsEditor,
      envPathsEditor,
      discoveredComposePaths,
      discoveredEnvFilePaths,
      gitComposeDiscoveryReady,
      gitComposeDiscoveryError,
      isDiscoveringGitPaths,
      refreshGitComposeDiscovery,
      original.spec,
      gitRefs,
      buildProjects,
      buildProjectsLoading,
      automatedOperationsEnabled,
      licensedUpdateBehaviors,
      operationalGuardrailsEnabled,
      deployedCommit,
      synchronizedCommit,
      effectiveConfigurationNames,
      fileProps,
      changeFiles,
      update.files,
      fileEpoch,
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
          Review the copied configuration before saving. Private files and SOPS credentials are excluded.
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
      {isComposeImport && importDraft && !isNativeSwarmImport && !isHost && (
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
          key={`${issue.code}:${issue.fieldPath ?? ''}`}
          type={blocksImport(issue) ? 'error' : 'warning'}
          title={blocksImport(issue) ? 'Import blocked' : 'Review required'}>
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
          of {importValidation.services.filter((service) => Number(service.runtimeContainerCount) > 0).length} existing
          services match the selected source.
        </AlertMessage>
      )}
      {isSwarmStack && !isComposeImport && (
        <AlertMessage type="info" title="Docker Swarm Stack">
          Saving validates this Stack for Docker Swarm. Select Apply after saving to deploy it to the cluster.
        </AlertMessage>
      )}
      {swarmPreflight?.issues.map((issue) => (
        <AlertMessage
          key={`${issue.code}:${issue.fieldPath ?? ''}`}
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
      {original.filesPending && !isHost && !bindingNotice && (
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
      {isHost && <FileDraftNotice status={fileDraftStatus} />}
      {hostDraftMissing && (
        <AlertMessage type="warning" title="Host file edits unavailable">
          Return to the original browser tab or discard this draft before continuing.
        </AlertMessage>
      )}
      <FormShell
        showValidationLink={mode === 'edit'}
        pendingChanges={!!update.files || host.editor.pendingChanges}
        renderPreview={
          !isHost && id
            ? (settings) => (
                <StackDraftPreview
                  key={fileScope}
                  stackId={id}
                  saved={savedFiles}
                  files={files}
                  canReveal={canReveal}
                  compose={original.spec?.$type === 'WebEditor' ? original.spec.composeFile : undefined}
                  draft={formUpdate.spec?.$type === 'WebEditor' ? formUpdate.spec.composeFile : undefined}
                  settings={settings}
                />
              )
            : isHost && id && currentPlatformId && canWriteFiles && canReveal && host.editor.pendingChanges
              ? (settings) => (
                  <HostDraftPreview
                    controller={host.editor}
                    stackId={id}
                    platformId={currentPlatformId}
                    settings={settings}
                  />
                )
              : undefined
        }
        mode={mode}
        schema={schema}
        original={formOriginal}
        update={formUpdate}
        setUpdate={setFormUpdate}
        preparePreview={
          !isHost && id
            ? previewSettings
            : ({ hostDraftId: _id, ...value }) =>
                value.files ? { ...value, files: value.files.map(withoutDraftId) } : value
        }
        normalizeUpdate={(patch) => {
          if ('hostDraftId' in patch && !patch.hostDraftId) {
            const { hostDraftId: _id, ...rest } = patch;
            return rest;
          }
          if (!('files' in patch)) return patch;
          // Restored drafts can contain a redundant file list and its version guard.
          if (patch.files && ((fileSetId && !attachments) || !sameWorkloadFiles(patch.files, savedFiles))) return patch;
          const { files: _files, rowVersion: _version, ...rest } = patch;
          return rest;
        }}
        onReset={() => {
          if (host.editor.pendingChanges) host.editor.reset();
          composeEdited.current = false;
          suggestedHostName.current = undefined;
          host.resetDraft();
          clearFiles();
          setFileEpoch((n) => n + 1);
          setFormUpdate({});
        }}
        onSave={async (value) => {
          const { files: _files, hostDraftId: _host, ...payload } = value;
          await handleSave(payload);
          clearFiles();
          setFileEpoch((n) => n + 1);
        }}
        pending={isPending || isSwarmPreflightPending || isImportValidationPending}
        disabled={disabled}
        saveDisabled={
          sops.blocked ||
          (!!update.hostDraftId &&
            (!hostAccess || !hostDraft || (id ? !host.editor.pendingChanges : !host.newHostFiles))) ||
          (pendingHostProtection && host.editor.pendingChanges) ||
          host.editor.saveDisabled ||
          (isHost && (!host.ready || (!id && !hostAllowed))) ||
          incomplete.length > 0 ||
          conflict ||
          (!!update.files && (!!fileError || !!loadingFiles)) ||
          (!!duplicateFrom && (isDuplicateDraftLoading || !duplicateDraft)) ||
          isImportValidationPending ||
          (isComposeImport && (isImportDraftLoading || !importDraft || hasRuntimeImportBlocker))
        }
        saveLabel={
          (importing && isHost) || isNativeSwarmImport
            ? 'Import Stack'
            : isComposeImport
              ? 'Import Project'
              : duplicateFrom
                ? 'Review & create'
                : undefined
        }
        confirmSave={
          duplicateFrom && !importing
            ? async (payload) => (await confirmSave(payload)) && copyReview.confirmSave(payload)
            : importing || isSwarmStack
              ? confirmSave
              : undefined
        }
        draftKey={duplicateFrom || hostReview || waitingForBaseline ? undefined : formDraftKey}
        draftStorage={draftStorage}
        draftVersion={id ? JSON.stringify([1, canWriteFiles, canReadEnv, canWriteEnv, canReveal]) : 1}
      />
      {copyReview.review}
      <ActionWithDialog
        renderTrigger={false}
        open={importConfirmationOpen}
        onOpenChange={(open) => !open && resolveImportConfirmation(false)}
        name={targetProject ?? ''}
        title="Import"
        icon={<FolderInput className="h-4 w-4" />}
        disabled={!targetProject || (isHost && !host.ready)}
        onClick={() => resolveImportConfirmation(true)}
        description={
          <>
            Citadel will start managing the existing{' '}
            {isNativeSwarmImport ? 'Docker Stack Services' : 'project containers'} as one Stack. Docker will not be
            changed now. Future Apply operations will use the reviewed{' '}
            {currentStackSource && stack_source[currentStackSource].label} source.
            {!isNativeSwarmImport && isSwarmStack
              ? ' On first Apply, Citadel will stop the Compose project without deleting its volumes and deploy it through Docker Swarm.'
              : ''}
          </>
        }
      />
    </div>
  );
};
