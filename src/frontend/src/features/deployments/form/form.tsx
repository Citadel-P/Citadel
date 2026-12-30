import { useQueryClient } from '@tanstack/react-query';
import { invalidateCredentials } from '@/features/credentials/queries';
import { useDeploymentSopsActor } from './sops-bindings';
import { CitadelIcons } from '@/lib/icons';
import { Braces, Files, KeyRound, PackagePlus } from 'lucide-react';
import { Checkbox } from '@/components/ui/checkbox';
import { advancedSection } from './advanced';
import { resourceDetails } from '@/components/custom/resource-details';
import { useQueryReconciliation } from '@/hooks/useQueryReconciliation';
import { fileForSave } from '@/lib/file-bindings';
import { ManagedFiles } from '@/components/custom/workload-files';
import { WorkloadEnvironment } from '@/components/custom/workload-environment';
import { omitUnchangedConfigFiles, useWorkloadDraft } from '@/lib/use-workload-draft';
import { useWorkloadProtections } from '@/features/platforms/forms/platform-security';
import { useConfigurationCopyReview } from '@/components/custom/use-configuration-copy-review';
import type { DeploymentImageInfo } from '@/api/generated/api.types';
import { useFormDraftKey } from '@/lib/form-drafts';
import {
  CreateDeploymentInput,
  PlatformView,
  ImageView,
  NetworkView,
  UpdateBehavior,
  DeploymentConfigView,
  PatchDeploymentInput,
  LookupResourceType,
  BuildRunStatus,
  LicenseCapability,
  AdoptionIssueSeverity,
  AdoptContainerInput,
  type AdoptionIssue,
} from '@/api/generated/api.types';
import {
  formEditorClass,
  FormShell,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  defineRowField,
  PortMappingField,
  ItemSelector,
  FieldSelect,
  FieldSwitch,
} from '@/components/custom/form-builder';
import { useState, useMemo, useEffect, useCallback, useRef } from 'react';
import { useWorkloadReconciliation } from '@/hooks/useWorkloadReconciliation';
import { useMutate, useRead, useSaveResource } from '@/lib/hooks';
import { useParams, useSearchParams } from 'react-router';
import { MultiResourceSelectorField, ResourceSelectorField } from '@/components/custom/common';
import { MonacoToArrayEditor } from '@/lib/monaco';
import { AlertMessage } from '@/components/custom/alert-message';
import { BuildImageProvenanceStatus } from '@/features/builds/build-image-provenance-status';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { Switch } from '@/components/ui/switch';
import { getDeploymentConfigurationNames } from './adoption-configuration-names';
import { portsAfterImageSourceChange, shouldApplyLocalImagePortDefaults } from './image-port-defaults';

const enum ImageSource {
  local = 'Local',
  external = 'External',
  build = 'Build',
}

const update_behaviors = {
  [UpdateBehavior.Disabled]: {
    label: 'Disabled',
    description: 'Do not check for updates automatically. Manual checks remain available.',
  },
  [UpdateBehavior.Notify]: {
    label: 'Notify Only',
    description: 'Periodically check for updates and alert me, but do not redeploy.',
  },
  [UpdateBehavior.AutoDeploy]: {
    label: 'Auto Deploy',
    description: 'Check periodically and redeploy when the image changes for this tag.',
  },
};

const image_source = {
  [ImageSource.local]: {
    label: 'Local',
    description: 'Use an image that already exists on the target Docker host.',
  },
  [ImageSource.external]: {
    label: 'External',
    description: 'Pull an image from a remote registry (Docker Hub, GitHub, etc.)',
  },
  [ImageSource.build]: {
    label: 'Build',
    description: 'Use the latest successful image produced by a Citadel build.',
  },
};

export type DeploymentInput = CreateDeploymentInput | PatchDeploymentInput;

function withoutSops(value: Partial<DeploymentInput>): Partial<DeploymentInput> {
  if (!value.spec || !('sops' in value.spec)) return value;
  const { sops: _sops, ...spec } = value.spec;
  const { spec: _spec, ...other } = value;
  return Object.keys(spec).length ? { ...other, spec } : other;
}

function previewDeployment(value: DeploymentInput) {
  const file = value.spec?.sops;
  if (!file?.content) return value;
  return {
    ...value,
    spec: { ...value.spec, sops: { path: file.path, status: 'Connect an age credential after saving' } },
  };
}

const EMPTY_RESOURCE_BINDING_LOOKUP: { name: string }[] = [];
const EMPTY_ADOPTION_ISSUES: AdoptionIssue[] = [];
export const DeploymentForm = ({
  mode,
  metadataChanged,
  bindingNotice,
  canViewResourceBindings,
  disabled: readOnly,
}: {
  mode: 'add' | 'edit';
  metadataChanged?: boolean;
  bindingNotice?: boolean;
  canViewResourceBindings?: boolean;
  disabled?: boolean;
}) => {
  const id = useParams().id;
  const [searchParams] = useSearchParams();
  const duplicateFrom = mode === 'add' ? searchParams.get('duplicateFrom') : null;
  const adoptFrom = mode === 'add' ? searchParams.get('adoptFrom') : null;
  const duplicateDraftLoadedRef = useRef<string | null>(null);
  const adoptionDraftLoadedRef = useRef<string | null>(null);
  const adoptionPreviewFingerprintRef = useRef<string | null>(null);
  const adoptionConfirmationResolver = useRef<((confirmed: boolean) => void) | null>(null);
  const [adoptionConfirmationOpen, setAdoptionConfirmationOpen] = useState(false);
  const [sensitiveImportPreference, setSensitiveImportPreference] = useState<{
    containerId: string;
    enabled: boolean;
  } | null>(null);
  const [update, setUpdate] = useState<Partial<DeploymentInput>>({});
  const reconcileQuery = useQueryReconciliation();
  const reconcile = useWorkloadReconciliation('Deployment', id);
  const { hasCapability: hasLicenseCapability } = useLicenseEntitlements();
  const automatedOperationsEnabled = hasLicenseCapability(LicenseCapability.AutomatedOperations);
  const operationalGuardrailsEnabled = hasLicenseCapability(LicenseCapability.OperationalGuardrails);

  const queryClient = useQueryClient();
  const { mutateAsync: createDeployment, savePrivate: createPrivate } = useMutate('createDeployment');
  const { mutateAsync: adoptContainer } = useMutate('adoptContainer');
  const { mutateAsync: updateDeployment, savePrivate: updatePrivate } = useMutate('updateDeployment');
  const { data: deploymentCfg } = useRead('getDeploymentConfig', { deploymentId: id });
  const { data: buildProjectsData, isFetching: buildProjectsLoading } = useRead('listBuildProjects');
  const { data: duplicateDraftData, isFetching: isDuplicateDraftLoading } = useRead(
    'getDeploymentDuplicateDraft',
    { deploymentId: duplicateFrom ?? '' },
    { enabled: mode === 'add' && !!duplicateFrom },
  );
  const { data: adoptionDraftData, isFetching: isAdoptionDraftLoading } = useRead(
    'getContainerAdoptionDraft',
    { id: adoptFrom ?? '' },
    { enabled: mode === 'add' && !!adoptFrom },
  );
  const { data: resourceBindingLookupData } = useRead('lookup', {
    query: {
      TargetResourceType: LookupResourceType.ResourceBinding,
      SourceResourceType: mode === 'edit' ? LookupResourceType.Deployment : undefined,
      SourceResourceId: mode === 'edit' ? id : undefined,
    },
  });

  const resource: DeploymentConfigView | undefined = deploymentCfg?.data;
  const waitingForBaseline = mode === 'edit' && !resource;
  const disabled = readOnly || waitingForBaseline;
  const duplicateDraft = duplicateDraftData?.data;
  const adoptionDraft = adoptionDraftData?.data;
  const trackingImage = adoptionDraft?.trackingImage;
  const duplicateWarnings = duplicateDraft?.warnings ?? [];
  const copyReview = useConfigurationCopyReview<DeploymentInput>({
    title: 'Review deployment copy',
    sourceName: duplicateDraft?.draft.duplicateSource?.resourceName ?? '',
    describe: (payload) => ({
      name: payload.name,
      warning:
        'Named volumes and host paths can reuse data on the destination platform. Check networks, published ports, bindings and credentials before deploying.',
      details: !!payload.spec?.volumes?.length && (
        <ul aria-label="Volume mounts" className="space-y-1 font-mono text-xs">
          {payload.spec.volumes.map((mount: string) => (
            <li key={mount}>{mount}</li>
          ))}
        </ul>
      ),
    }),
  });
  const adoptionIssues = adoptionDraft?.issues ?? EMPTY_ADOPTION_ISSUES;
  const sourceImageUnavailable = adoptionIssues.some((issue) => issue.code === 'SOURCE_IMAGE_UNAVAILABLE');
  const availableImageSources = useMemo(
    () =>
      sourceImageUnavailable
        ? {
            ...image_source,
            [ImageSource.external]: {
              ...image_source[ImageSource.external],
              description: 'Use a registry image for future Apply operations. Adoption will not pull it.',
            },
            [ImageSource.build]: {
              ...image_source[ImageSource.build],
              description: 'A missing original image cannot be validated against a build project.',
              disabled: true,
            },
          }
        : image_source,
    [sourceImageUnavailable],
  );
  const sensitiveAdoptionIssues = adoptionIssues.filter(
    (issue) => issue.code === 'SENSITIVE_ENVIRONMENT_VALUE_REQUIRED',
  );
  const importSensitiveEnvironmentAsSecrets =
    adoptionDraft?.canImportSensitiveEnvironmentValues === true &&
    (sensitiveImportPreference?.containerId === adoptFrom ? sensitiveImportPreference.enabled : true);
  const overrides = importSensitiveEnvironmentAsSecrets ? adoptionDraft?.inheritedRevisions : undefined;
  const reviewedOverrides = useRef<typeof overrides>(undefined);
  const overrideNames = Object.keys(overrides ?? {});
  const overrideKey = JSON.stringify(overrides);
  const [confirmedOverrides, setConfirmedOverrides] = useState<string>();
  const visibleAdoptionIssues = importSensitiveEnvironmentAsSecrets
    ? adoptionIssues.filter((issue) => issue.code !== 'SENSITIVE_ENVIRONMENT_VALUE_REQUIRED')
    : adoptionIssues;
  const adoptionContainerName = adoptionDraft?.source.name?.replace(/^\/+/, '') ?? '';
  const hasAdoptionBlocker = adoptionIssues.some((issue) => issue.severity === AdoptionIssueSeverity.Blocker);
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
        setConfirmedOverrides(undefined);
        adoptionConfirmationResolver.current = resolve;
        setAdoptionConfirmationOpen(true);
      }),
    [setAdoptionConfirmationOpen],
  );
  const formDraftKey = adoptFrom
    ? `deployment:adopt:${adoptFrom}`
    : duplicateFrom
      ? `deployment:duplicate:${duplicateFrom}`
      : `deployment:${id ?? 'new'}`;
  const scopedDraftKey = useFormDraftKey(formDraftKey);

  const latest = resource ?? ({} as DeploymentConfigView);
  const { original, stale } = useWorkloadDraft(
    mode === 'edit' ? id : undefined,
    latest,
    Object.keys(update).length > 0,
  );

  // Fallback Logic: Check `update` first, then `original`.
  const currentPlatformId = update.platformId ?? original.platformId;
  const protectionResourceId = mode === 'edit' && currentPlatformId === original.platformId ? id : undefined;
  const { policy } = useWorkloadProtections(currentPlatformId, 'Deployment', protectionResourceId);
  const currentSpec = { ...original.spec, ...update.spec };
  const sopsActor = useDeploymentSopsActor(
    !disabled && !adoptFrom && !duplicateFrom && (mode === 'add' || !!canViewResourceBindings),
    mode === 'add',
  );
  const currentImage = update.spec?.image ?? original.spec?.image;
  const provider = currentImage?.$type;
  const updateRestriction =
    provider === ImageSource.build
      ? 'Use Redeploy On Build for build images.'
      : provider !== ImageSource.external
        ? 'Auto update requires an external image source.'
        : (currentImage as DeploymentImageInfoExternalImage).imageTag?.includes('@')
          ? 'Auto update is unavailable for an image pinned by digest.'
          : duplicateFrom
            ? 'Configure auto update after creating the copy.'
            : undefined;
  const licensedUpdateBehaviors = useMemo(
    () => ({
      ...update_behaviors,
      [UpdateBehavior.AutoDeploy]: {
        ...update_behaviors[UpdateBehavior.AutoDeploy],
        label: 'Auto Deploy',
        disabled: !operationalGuardrailsEnabled,
        requiredLicense: !operationalGuardrailsEnabled ? ('Team' as const) : undefined,
      },
    }),
    [operationalGuardrailsEnabled],
  );
  const buildProjects = useMemo(() => buildProjectsData?.data.projects ?? [], [buildProjectsData?.data.projects]);
  const buildProjectOptions = useMemo(
    () =>
      buildProjects.map((project) => ({
        value: project.id,
        label: (
          <span className="flex min-w-0 flex-col">
            <span className="truncate">{project.name}</span>
            <span className="truncate text-xs text-muted-foreground">
              {project.imageRepository}:{project.branch}
            </span>
          </span>
        ),
      })),
    [buildProjects],
  );
  const effectiveResourceBindings = resourceBindingLookupData?.data ?? EMPTY_RESOURCE_BINDING_LOOKUP;
  const effectiveConfigurationNames = useMemo(
    () =>
      getDeploymentConfigurationNames(
        effectiveResourceBindings.map((entry) => entry.name),
        adoptionIssues,
        importSensitiveEnvironmentAsSecrets,
      ),
    [effectiveResourceBindings, adoptionIssues, importSensitiveEnvironmentAsSecrets],
  );

  const localImageId = (currentImage as DeploymentImageInfoLocalImage | undefined)?.imageId;
  const requestedImagePortDefaultsRef = useRef<string | null>(null);
  const shouldLoadImagePorts =
    !adoptFrom && currentImage?.$type === ImageSource.local && !!currentPlatformId && !!localImageId;
  const { data, isSuccess: imageInfoIsSuccess } = useRead(
    'getExposedPorts',
    {
      platformId: currentPlatformId,
      imageId: localImageId,
    },
    { enabled: shouldLoadImagePorts },
  );

  useEffect(() => {
    const requestedImageId = requestedImagePortDefaultsRef.current;
    const hasResponse =
      imageInfoIsSuccess && data?.data?.ports !== undefined && currentImage?.$type === ImageSource.local;
    if (!hasResponse || requestedImageId !== localImageId) return;

    const serverPorts = data.data.ports ?? [];
    const userPorts = update.spec?.ports;
    requestedImagePortDefaultsRef.current = null;
    if (!shouldApplyLocalImagePortDefaults(requestedImageId, localImageId, userPorts)) return;

    setUpdate(
      (prev) =>
        ({
          ...prev,
          spec: {
            ...(prev.spec ?? {}),
            ports: serverPorts,
          },
        }) as Partial<DeploymentInput>,
    );
  }, [imageInfoIsSuccess, data?.data?.ports, currentImage?.$type, localImageId, update.spec?.ports]);

  useEffect(() => {
    if (!duplicateFrom || !duplicateDraft?.draft || duplicateDraftLoadedRef.current === duplicateFrom) return;

    duplicateDraftLoadedRef.current = duplicateFrom;
    setUpdate(duplicateDraft.draft as Partial<DeploymentInput>);
  }, [duplicateFrom, duplicateDraft?.draft]);

  useEffect(() => {
    if (!adoptFrom || !adoptionDraft?.draft || adoptionDraftLoadedRef.current === adoptFrom) return;

    adoptionDraftLoadedRef.current = adoptFrom;
    adoptionPreviewFingerprintRef.current = adoptionDraft.previewFingerprint;
    setUpdate(adoptionDraft.draft as Partial<DeploymentInput>);
  }, [adoptFrom, adoptionDraft?.draft, adoptionDraft?.previewFingerprint]);

  useEffect(() => {
    if (metadataChanged && scopedDraftKey) localStorage.removeItem(scopedDraftKey);
  }, [metadataChanged, scopedDraftKey]);

  const { save: handleSave, isPending } = useSaveResource<DeploymentInput, any>({
    mode,
    basePath: 'deployments',
    entityName: 'Deployment',
    onCreate: (payload) => {
      if (adoptFrom && adoptionDraft) {
        const createPayload = payload as CreateDeploymentInput;
        const previewFingerprint = adoptionPreviewFingerprintRef.current;
        if (!previewFingerprint) {
          return Promise.reject(new Error('Reload the container adoption draft before continuing.'));
        }

        const adoptionPayload: AdoptContainerInput = {
          name: createPayload.name,
          description: createPayload.description,
          spec: createPayload.spec,
          previewFingerprint,
          tagIds: createPayload.tagIds ?? undefined,
          importSensitiveEnvironmentAsSecrets,
          inheritedRevisions: reviewedOverrides.current,
        };
        return adoptContainer({ id: adoptFrom, data: adoptionPayload }).then(async (response) => {
          const platformId = adoptionDraft.source.platformId;
          await reconcileQuery('containers:' + platformId, 'listContainers', { id: platformId });
          return response;
        });
      }

      const data = payload as CreateDeploymentInput;
      return data.spec.sops?.content ? createPrivate({ data }) : createDeployment({ data });
    },
    onUpdate: async (payload) => {
      if (!id) throw new Error('A resource ID is required to update this resource.');
      // A replacement must never inherit the previous file's credential or revision
      // from FormBuilder's deep merge. Omit the binding on unrelated settings edits.
      const sops = update.spec?.sops;
      const data = { platformId: payload.platformId, rowVersion: original.rowVersion, spec: { ...payload.spec, sops } };
      const save = sops?.content ? updatePrivate : updateDeployment;
      const result = await save({ deploymentId: id, data });
      const previous = original.spec?.sops?.credentialId;
      if (sops !== undefined && previous) void invalidateCredentials(queryClient, [previous]);
      return result;
    },
    onRefresh: () => reconcile(),
  });

  const schema = useMemo(
    () => ({
      general: defineSection<DeploymentInput>({
        title: '',
        items: [
          ...(mode === 'add'
            ? [
                defineField<DeploymentInput>({
                  key: 'platformId',
                  navigation: { icon: CitadelIcons.Platform },
                  label: 'Platform',
                  required: true,
                  disabled: !!adoptFrom,
                  render: (value, set) => (
                    <ResourceSelectorField
                      sourceType={LookupResourceType.Deployment}
                      targetType={LookupResourceType.Platform}
                      sourceResourceId={id}
                      selected={value}
                      onSelect={(v: PlatformView | undefined) => set({ platformId: v?.id })}
                      placeholder="Select Platform"
                    />
                  ),
                }),
                resourceDetails({
                  namePlaceholder: 'e.g. production-web-server',
                  disabled,
                }),
              ]
            : []),
          defineGroupField<DeploymentInput>({
            id: 'image',
            navigation: { icon: CitadelIcons.Image },
            label: 'Image',
            items: [
              defineField<DeploymentInput, 'spec.image.$type'>({
                label: 'Image',
                ariaLabel: 'Image Source',
                key: 'spec.image.$type',
                description: trackingImage
                  ? 'Choose External and select a registry to track the original image without redeploying.'
                  : undefined,
                required: true,
                validate: (v) => (!v ? 'Source is required' : null),
                render: (val, set) => {
                  return (
                    <ItemSelector
                      segmented
                      collection={availableImageSources}
                      value={val}
                      onChange={(v: ImageSource) =>
                        set((prev) => ({
                          spec: {
                            ...(prev.spec as DeploymentInput['spec']),
                            image:
                              v === ImageSource.build
                                ? ({ $type: 'Build', buildProjectId: '', redeployOnBuild: false } as any)
                                : v === ImageSource.external && trackingImage
                                  ? { $type: v, imageTag: trackingImage, registryId: '' }
                                  : ({ $type: v } as any),
                            updateBehavior:
                              v !== ImageSource.external
                                ? UpdateBehavior.Disabled
                                : (prev.spec?.updateBehavior ?? UpdateBehavior.Disabled),
                            ports: portsAfterImageSourceChange(!!adoptFrom, prev.spec?.ports),
                          },
                        }))
                      }
                    />
                  );
                },
              }),
              provider === ImageSource.external
                ? defineRowField<DeploymentInput>({
                    id: 'imageRow',
                    columns: 'narrow-first',
                    fields: [
                      defineField<DeploymentInput, 'spec.image.registryId'>({
                        key: 'spec.image.registryId',
                        label: 'Container Registry',
                        required: true,
                        render: (val, set) => {
                          return (
                            <ResourceSelectorField
                              sourceType={LookupResourceType.Deployment}
                              targetType={LookupResourceType.Registry}
                              sourceResourceId={id}
                              selected={val}
                              onSelect={(v: ImageView | undefined) =>
                                set((prev) => ({
                                  spec: {
                                    ...prev.spec!,
                                    image: {
                                      ...((prev.spec?.image as DeploymentImageInfoExternalImage) ?? {}),
                                      $type: 'External',
                                      registryId: v?.id ?? '',
                                    } satisfies DeploymentImageInfoExternalImage,
                                  },
                                }))
                              }
                              placeholder="Select Container Registry"
                            />
                          );
                        },
                      }),
                      defineField<DeploymentInput, 'spec.image.imageTag'>({
                        key: 'spec.image.imageTag',
                        label: 'Image Reference',
                        required: true,
                        render: (val, set) => {
                          return (
                            <FieldInput
                              value={val}
                              onChange={(v: string) =>
                                set((prev) => ({
                                  spec: {
                                    ...prev.spec!,
                                    ...(v.includes('@') && { updateBehavior: UpdateBehavior.Disabled }),
                                    image: {
                                      ...((prev.spec?.image as DeploymentImageInfoExternalImage) ?? {}),
                                      $type: 'External',
                                      imageTag: v,
                                    } satisfies DeploymentImageInfoExternalImage,
                                  },
                                }))
                              }
                              placeholder="e.g. nginx:latest"
                              className="w-full max-w-full"
                            />
                          );
                        },
                      }),
                    ],
                  })
                : provider === ImageSource.build
                  ? defineField<DeploymentInput, 'spec.image.buildProjectId'>({
                      key: 'spec.image.buildProjectId',
                      label: 'Build',
                      required: true,
                      inlineDescription: true,
                      description:
                        buildProjectsLoading || buildProjectOptions.length
                          ? 'Deploy the latest successful image from this project.'
                          : undefined,
                      validate: (v) => {
                        if (!v) return 'Build is required';
                        if (!buildProjectsLoading && !buildProjects.some((project) => project.id === v)) {
                          return 'Selected build is no longer available';
                        }
                        return null;
                      },
                      render: (val, set) => {
                        const hasSelection = buildProjectOptions.some((option) => option.value === val);
                        const selectedProject = buildProjects.find((project) => project.id === val);
                        const latestRun = selectedProject?.latestRun;
                        const latestImageReference = latestRun?.imageReferences?.[0];
                        const hasSuccessfulImage =
                          latestRun?.status === BuildRunStatus.Succeeded && !!latestImageReference;
                        return (
                          <div className="flex max-w-lg flex-col gap-2">
                            <FieldSelect
                              value={hasSelection ? val : undefined}
                              options={buildProjectOptions}
                              disabled={disabled || buildProjectsLoading || buildProjectOptions.length === 0}
                              placeholder={buildProjectsLoading ? 'Loading builds...' : 'Select build'}
                              onChange={(buildProjectId) =>
                                set((prev) => ({
                                  spec: {
                                    ...prev.spec!,
                                    image: {
                                      ...((prev.spec?.image as DeploymentImageInfoBuildImage) ?? {}),
                                      $type: 'Build',
                                      buildProjectId,
                                    } satisfies DeploymentImageInfoBuildImage,
                                    updateBehavior: UpdateBehavior.Disabled,
                                  },
                                }))
                              }
                            />
                            {!buildProjectsLoading && buildProjectOptions.length === 0 ? (
                              <AlertMessage type="warning" title="No builds available">
                                Create a build project to use this source.
                              </AlertMessage>
                            ) : val && !selectedProject && !buildProjectsLoading ? (
                              <AlertMessage type="warning" title="Build unavailable">
                                The selected build no longer exists. Select another build before saving.
                              </AlertMessage>
                            ) : selectedProject && hasSuccessfulImage ? (
                              <BuildImageProvenanceStatus
                                value={currentImage as DeploymentImageInfoBuildImage}
                                latestImageReference={latestImageReference}
                                latestDigest={latestRun?.imageDigest}
                                latestBuildRunId={latestRun?.id}
                              />
                            ) : selectedProject && latestRun ? (
                              <AlertMessage type="warning" title={`Latest run ${latestRun.status}`}>
                                Deployment can be saved, but it cannot apply this build image until a run succeeds.
                              </AlertMessage>
                            ) : selectedProject ? (
                              <AlertMessage type="info" title="No build image yet">
                                Deployment can be saved, but it cannot apply this build image until the first build
                                succeeds.
                              </AlertMessage>
                            ) : null}
                          </div>
                        );
                      },
                    })
                  : defineField<DeploymentInput, 'spec.image.imageId'>({
                      key: 'spec.image.imageId',
                      label: 'Local Image',
                      required: true,
                      render: (val, set) => (
                        <ResourceSelectorField
                          sourceType={id ? LookupResourceType.Deployment : LookupResourceType.Platform}
                          targetType={LookupResourceType.Image}
                          sourceResourceId={id ?? currentPlatformId}
                          platformId={currentPlatformId}
                          queryEnabled={!!currentPlatformId}
                          selected={val}
                          onSelect={(v: ImageView | undefined) => {
                            const selectedImageId = v?.id ?? '';
                            requestedImagePortDefaultsRef.current = adoptFrom ? null : selectedImageId || null;
                            set((prev) => ({
                              spec: {
                                ...prev.spec!,
                                image: {
                                  ...((prev.spec?.image as DeploymentImageInfoLocalImage) ?? {}),
                                  $type: 'Local',
                                  imageId: selectedImageId,
                                } satisfies DeploymentImageInfoLocalImage,
                                ports: adoptFrom ? prev.spec?.ports : [],
                              },
                            }));
                          }}
                          placeholder="Select Image"
                        />
                      ),
                    }),
              ...(provider === ImageSource.build
                ? [
                    defineField<DeploymentInput, 'spec.image.redeployOnBuild'>({
                      key: 'spec.image.redeployOnBuild',
                      label: 'Redeploy On Build',
                      dirtyDefault: false,
                      inlineDescription: true,
                      description: adoptFrom
                        ? 'Builds can redeploy this container after your first manual deployment.'
                        : 'Redeploy after a successful build.',
                      requiredLicense: automatedOperationsEnabled ? undefined : 'Team',
                      render: (val, set) => (
                        <FieldSwitch
                          id="deployment-redeploy-on-build"
                          checked={val ?? false}
                          disabled={disabled || !!duplicateFrom || (!val && !automatedOperationsEnabled)}
                          onChange={(redeployOnBuild) =>
                            set((prev) => ({
                              spec: {
                                ...prev.spec!,
                                image: {
                                  ...((prev.spec?.image as DeploymentImageInfoBuildImage) ?? {}),
                                  $type: 'Build',
                                  redeployOnBuild,
                                } satisfies DeploymentImageInfoBuildImage,
                                updateBehavior: UpdateBehavior.Disabled,
                              },
                            }))
                          }
                        />
                      ),
                    }),
                  ]
                : []),
            ],
          }),
          defineGroupField<DeploymentInput>({
            id: 'networks',
            navigation: { icon: CitadelIcons.Network, count: currentSpec.networks?.length },
            label: 'Networks',
            title: 'Networking',
            items: [
              defineField({
                label: 'Networks',
                key: 'spec.networks',
                required: true,
                validate: (v) => (!v ? 'Source is required' : null),
                render: (value, set) => (
                  <MultiResourceSelectorField
                    targetType={LookupResourceType.Network}
                    sourceType={LookupResourceType.Deployment}
                    sourceResourceId={mode == 'add' ? undefined : id}
                    platformId={currentPlatformId}
                    queryEnabled={!!currentPlatformId}
                    selected={value ?? []}
                    onSelect={(v: NetworkView[] | undefined) =>
                      set((prev) => ({
                        spec: {
                          ...prev.spec!,
                          networks: v?.map((s) => s.name) ?? [],
                        },
                      }))
                    }
                    className="min-h-(--control-height)"
                    placeholder="Select networks"
                    valueKey="name"
                  />
                ),
              }),
              provider === ImageSource.local
                ? defineField({
                    label: 'Ports',
                    key: 'spec.ports',
                    required: false,
                    render: (value, set) => (
                      <PortMappingField
                        ports={value ?? []}
                        set={(v: string[] | undefined) =>
                          set((prev) => ({
                            spec: {
                              ...prev.spec!,
                              ports: v?.map((s) => s) ?? [],
                            },
                          }))
                        }
                      />
                    ),
                  })
                : defineField({
                    label: 'Ports',
                    key: 'spec.ports',
                    required: false,
                    render: (value, set) => (
                      <MonacoToArrayEditor
                        className={formEditorClass}
                        value={value}
                        helperText="# 8080:8080/tcp"
                        language="key_value"
                        onChange={(p: string[] | undefined) =>
                          set((prev) => ({
                            spec: {
                              ...prev.spec!,
                              ports: p ?? [],
                            },
                          }))
                        }
                      />
                    ),
                  }),
            ],
          }),
          defineField({
            key: 'spec.volumes',
            navigation: { icon: CitadelIcons.Volume, count: currentSpec.volumes?.length },
            label: 'Volumes',
            inlineDescription: true,
            description: 'Configure bind mounts or named volumes.',
            required: false,
            render: (value, set) => (
              <MonacoToArrayEditor
                className={formEditorClass}
                value={value}
                helperText="# my-volume:/data or /config:/etc/config:ro"
                language="string_list"
                onChange={(v: string[] | undefined) =>
                  set((prev) => ({
                    spec: {
                      ...prev.spec!,
                      volumes: v ?? [],
                    },
                  }))
                }
              />
            ),
          }),
          defineField({
            key: 'spec.environmentVariables',
            navigation: { icon: Braces, count: currentSpec.environmentVariables?.length },
            label: 'Environment',
            render: (value, set) => (
              <WorkloadEnvironment
                value={value ?? []}
                saved={original.spec?.environmentVariables}
                resource="deployment"
                names={effectiveConfigurationNames}
                lookup={resourceBindingLookupData?.data}
                disabled={disabled}
                canLoad={!adoptFrom && !duplicateFrom}
                sops={canViewResourceBindings || sopsActor ? currentSpec.sops : undefined}
                savedPreview={
                  sopsActor && id && currentSpec.sops?.revision
                    ? { actor: sopsActor, deploymentId: id, revision: currentSpec.sops.revision }
                    : undefined
                }
                onEncrypted={
                  sopsActor ? (sops) => set((previous) => ({ spec: { ...previous.spec!, sops } })) : undefined
                }
                onChange={(environmentVariables) =>
                  set((previous) => ({ spec: { ...previous.spec!, environmentVariables } }))
                }
              />
            ),
          }),
          defineField({
            key: 'spec.configFiles',
            navigation: { icon: Files, count: currentSpec.configFiles?.length },
            ignoreFormDisabled: true,
            label: 'Configuration Files',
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
          defineField({
            key: 'spec.updateBehavior',
            navigation: {
              icon: CitadelIcons.Updates,
              enabled:
                currentSpec.updateBehavior === UpdateBehavior.Notify ||
                currentSpec.updateBehavior === UpdateBehavior.AutoDeploy,
            },
            label: 'Auto Update',
            inlineDescription: true,
            description:
              updateRestriction ??
              (adoptFrom
                ? 'Checks can start after adoption. Auto Deploy starts after your first manual deployment.'
                : 'Choose how to handle changes to the configured image tag.'),
            render: (value, set) => (
              <ItemSelector
                collection={licensedUpdateBehaviors}
                value={value}
                disabled={!!updateRestriction}
                onChange={(updateBehavior: UpdateBehavior) =>
                  set((prev) => ({
                    spec: { ...prev.spec!, updateBehavior },
                  }))
                }
              />
            ),
          }),
        ],
      }),
      Advanced: advancedSection({ disabled, policy, originalResources: original.spec?.resourceSpec }),
    }),
    [
      provider,
      automatedOperationsEnabled,
      licensedUpdateBehaviors,
      currentPlatformId,
      policy,
      currentImage,
      updateRestriction,
      currentSpec.networks?.length,
      currentSpec.volumes?.length,
      currentSpec.environmentVariables?.length,
      currentSpec.sops,
      sopsActor,
      canViewResourceBindings,
      currentSpec.configFiles?.length,
      currentSpec.updateBehavior,
      availableImageSources,
      trackingImage,
      mode,
      id,
      effectiveConfigurationNames,
      original.spec?.resourceSpec,
      original.spec?.configFiles,
      original.spec?.environmentVariables,
      resourceBindingLookupData?.data,
      disabled,
      adoptFrom,
      duplicateFrom,
      buildProjects,
      buildProjectOptions,
      buildProjectsLoading,
    ],
  );

  return (
    <div className="flex flex-col gap-3">
      {duplicateFrom && (
        <AlertMessage type="info" title={isDuplicateDraftLoading ? 'Loading duplicate draft' : 'Duplicate draft'}>
          No deployment has been created yet. Review the copied configuration, then save it to create the deployment.
        </AlertMessage>
      )}
      {duplicateWarnings.map((warning) => (
        <AlertMessage key={`${warning.code}:${warning.fieldPath ?? ''}`} type="warning" title={warning.code}>
          {warning.message}
        </AlertMessage>
      ))}
      {adoptFrom && (
        <AlertMessage type="info" title={isAdoptionDraftLoading ? 'Inspecting container' : 'Adopt container'}>
          Citadel will attach the existing container to this deployment without recreating or restarting it. Review the
          generated configuration before confirming.
        </AlertMessage>
      )}
      {adoptFrom && adoptionDraft?.canImportSensitiveEnvironmentValues && sensitiveAdoptionIssues.length > 0 && (
        <div className="flex flex-col items-start gap-2 rounded-md border p-3">
          <div className="flex min-w-0 gap-3">
            <KeyRound className="mt-0.5 h-4 w-4 shrink-0 text-muted-foreground" />
            <div className="min-w-0">
              <div className="text-sm font-medium">Import detected values as Citadel secrets</div>
              <div className="mt-1 text-xs text-muted-foreground">
                Encrypt {sensitiveAdoptionIssues.length} detected sensitive{' '}
                {sensitiveAdoptionIssues.length === 1 ? 'value' : 'values'} and bind{' '}
                {sensitiveAdoptionIssues.length === 1 ? 'it' : 'them'} to this deployment. The values never leave the
                server.
              </div>
            </div>
          </div>
          <Switch
            className="ml-7"
            checked={importSensitiveEnvironmentAsSecrets}
            onCheckedChange={(checked) =>
              adoptFrom &&
              setSensitiveImportPreference({
                containerId: adoptFrom,
                enabled: checked,
              })
            }
            aria-label="Import detected values as Citadel secrets"
          />
        </div>
      )}
      {visibleAdoptionIssues.map((issue) => (
        <AlertMessage
          key={`${issue.code}:${issue.fieldPath ?? ''}`}
          type={issue.severity === AdoptionIssueSeverity.Blocker ? 'error' : 'warning'}
          title={issue.severity === AdoptionIssueSeverity.Blocker ? 'Adoption blocked' : 'Review required'}>
          {issue.message}
        </AlertMessage>
      ))}
      {resource?.filesPending && !bindingNotice && (
        <AlertMessage type="info" title="Redeployment required">
          Redeploy to apply the saved configuration file changes.
        </AlertMessage>
      )}
      {stale && !isPending && (
        <AlertMessage type="warning" title="Configuration changed">
          Your edits are still open. Copy them before discarding the draft to load the latest version.
        </AlertMessage>
      )}
      <FormShell
        showValidationLink={mode === 'edit'}
        mode={mode}
        schema={schema}
        original={original}
        update={update}
        setUpdate={setUpdate}
        prepareDraft={withoutSops}
        preparePreview={previewDeployment}
        normalizeUpdate={(patch) => {
          const next = omitUnchangedConfigFiles(patch, original.spec?.configFiles);
          return next.spec?.sops === null && !original.spec?.sops ? withoutSops(next) : next;
        }}
        onReset={() => setUpdate({})}
        onSave={async (value) => {
          await handleSave(
            value.spec?.configFiles
              ? { ...value, spec: { ...value.spec, configFiles: value.spec.configFiles.map(fileForSave) } }
              : value,
          );
        }}
        pending={isPending}
        disabled={disabled}
        saveDisabled={
          stale ||
          (!!duplicateFrom && (isDuplicateDraftLoading || !duplicateDraft)) ||
          (!!adoptFrom && (isAdoptionDraftLoading || !adoptionDraft || hasAdoptionBlocker))
        }
        saveLabel={adoptFrom ? 'Adopt Container' : duplicateFrom ? 'Review & create' : undefined}
        confirmSave={adoptFrom ? confirmAdoption : duplicateFrom ? copyReview.confirmSave : undefined}
        draftKey={duplicateFrom || waitingForBaseline ? undefined : formDraftKey}
        draftVersion={original.rowVersion ?? 1}
      />
      {copyReview.review}
      <ActionWithDialog
        renderTrigger={false}
        open={adoptionConfirmationOpen}
        onOpenChange={(open) => !open && resolveAdoptionConfirmation(false)}
        name={adoptionContainerName}
        title="Adopt"
        icon={<PackagePlus className="h-4 w-4" />}
        disabled={!adoptionContainerName || (overrideNames.length > 0 && confirmedOverrides !== overrideKey)}
        onClick={() => {
          reviewedOverrides.current = overrides;
          resolveAdoptionConfirmation(true);
        }}
        description={
          <>
            Citadel will adopt this container as a managed deployment without changing the running container. The next
            Apply will recreate it using the reviewed configuration.
            {importSensitiveEnvironmentAsSecrets &&
              ' Any detected sensitive values will be saved as encrypted Citadel secrets.'}
            {overrideNames.length > 0 && (
              <label className="mt-3 flex items-start gap-2">
                <Checkbox
                  checked={confirmedOverrides === overrideKey}
                  onCheckedChange={(checked) => setConfirmedOverrides(checked === true ? overrideKey : undefined)}
                />
                Override the inherited bindings for {overrideNames.join(', ')} with local secrets.
              </label>
            )}
          </>
        }
      />
    </div>
  );
};

type DeploymentImageInfoBuildImage = Extract<DeploymentImageInfo, { $type: 'Build' }>;
type DeploymentImageInfoExternalImage = Extract<DeploymentImageInfo, { $type: 'External' }>;
type DeploymentImageInfoLocalImage = Extract<DeploymentImageInfo, { $type: 'Local' }>;
