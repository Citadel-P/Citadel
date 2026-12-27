import {
  AuthorizedProject,
  StackBuildImageBinding,
  BuildRunStatus,
  type HostImagesView,
  type HostPrebuiltView,
} from '@/api/generated/api.types';
import { FieldInput, FieldSwitch, FieldSelect } from '@/components/custom/form-builder';
import { useMemo } from 'react';
import { useRead } from '@/lib/hooks';
import { LicenseFeatureIndicator } from '@/components/custom/license-feature-indicator';
import { Button } from '@/components/ui/button';
import { Plus, Trash2 } from 'lucide-react';
import { BuildImageProvenanceStatus } from '@/features/builds/build-image-provenance-status';

// Only a Host selection pins a published run. Keep the requested pin separate
// from the applied/resolved provenance owned by the server.
type Pin = Pick<HostPrebuiltView, 'runId' | 'reference'>;
type Binding = StackBuildImageBinding & { pin?: Pin };

export function publishedBindings(images?: HostImagesView | null): Binding[] {
  return (images?.prebuilt ?? []).map(({ service, projectId, runId, reference }) => ({
    serviceName: service,
    buildProjectId: projectId,
    redeployOnBuild: false,
    pin: { runId, reference },
  }));
}

export function publishedImages(registryId: string, bindings: Binding[]): HostImagesView {
  return {
    registryId,
    prebuilt: bindings.map(({ serviceName, buildProjectId, pin }) => ({
      service: serviceName,
      projectId: buildProjectId,
      runId: pin?.runId ?? '',
      reference: pin?.reference ?? '',
    })),
  };
}

function PublishedBuild({
  binding,
  registryId,
  disabled,
  onChange,
}: {
  binding: Binding;
  registryId: string;
  disabled?: boolean;
  onChange: (pin: Pin) => void;
}) {
  const projectId = binding.buildProjectId;
  const { data, isFetching } = useRead(
    'listBuildRuns',
    { query: { projectId, limit: 50 } },
    { enabled: !!projectId && !disabled },
  );
  const runs = (data?.data.runs ?? []).filter(
    (run) =>
      run.status === BuildRunStatus.Succeeded &&
      run.buildProjectId === projectId &&
      run.registryId === registryId &&
      !!run.imageReferences[0] &&
      /^sha256:[a-f0-9]{64}$/.test(run.imageDigest ?? ''),
  );
  return (
    <>
      <span className="mt-1 text-xs text-muted-foreground">Published build</span>
      <FieldSelect
        aria-label="Published build"
        value={binding.pin?.runId ?? ''}
        placeholder={
          projectId && !isFetching && !runs.length ? 'No published builds for this registry' : 'Published build'
        }
        className="w-full max-w-full"
        disabled={disabled || !projectId || !runs.length}
        options={runs.map((run) => ({
          value: run.id,
          label: `${run.imageReferences[0]} · ${run.imageDigest?.slice(7, 19)}`,
        }))}
        onChange={(runId) => {
          const run = runs.find((r) => r.id === runId);
          if (!run?.imageDigest) return;
          const repository = run.imageReferences[0].split('@')[0].replace(/:[^/]+$/, '');
          onChange({ runId, reference: repository + '@' + run.imageDigest });
        }}
      />
      {binding.pin?.reference && <p className="break-all font-mono text-xs">{binding.pin.reference}</p>}
    </>
  );
}

const EMPTY_PROJECTS: AuthorizedProject[] = [];

export const StackBuildImageBindingsField = ({
  value,
  publishedRegistryId,
  disabled,
  automatedOperationsEnabled,
  duplicating,
  onChange,
}: {
  value?: Binding[] | null;
  publishedRegistryId?: string;
  disabled?: boolean;
  automatedOperationsEnabled: boolean;
  duplicating: boolean;
  onChange: (value: Binding[]) => void;
}) => {
  const { data, isFetching: isLoading } = useRead('listBuildProjects');
  const projects = data?.data.projects ?? EMPTY_PROJECTS;
  const bindings = value ?? [];
  const projectOptions = useMemo(
    () =>
      projects.map((project) => ({
        value: project.id,
        label: (
          <span className="flex min-w-0 flex-col">
            <span className="truncate">{project.name}</span>
            <span className="truncate text-xs text-muted-foreground in-data-[slot=select-trigger]:hidden">
              {project.imageRepository}:{project.branch}
            </span>
          </span>
        ),
      })),
    [projects],
  );

  const setBinding = (index: number, patch: Partial<Binding>) => {
    const next = bindings.map((binding, currentIndex) =>
      currentIndex === index
        ? {
            ...binding,
            ...patch,
          }
        : binding,
    );
    onChange(next);
  };

  const removeBinding = (index: number) => {
    onChange(bindings.filter((_, currentIndex) => currentIndex !== index));
  };

  return (
    <div className="flex flex-col gap-3">
      {bindings.map((binding, index) => {
        const hasProjectSelection = projectOptions.some((option) => option.value === binding.buildProjectId);
        const selectedProject = projects.find((project) => project.id === binding.buildProjectId);
        const latestRun = selectedProject?.latestRun;
        const latestImageReference = latestRun?.imageReferences?.[0];
        const hasSuccessfulImage = latestRun?.status === BuildRunStatus.Succeeded && !!latestImageReference;
        return (
          <div
            key={index}
            className="grid gap-3 border-b border-border/60 pb-3 @2xl/form:grid-cols-[minmax(0,1fr)_minmax(0,1.4fr)_auto]">
            <div className="flex min-w-0 flex-col gap-1">
              <span className="text-xs text-muted-foreground">Compose service</span>
              <FieldInput
                aria-label="Compose service"
                value={binding.serviceName}
                disabled={disabled}
                onChange={(serviceName) => setBinding(index, { serviceName })}
                placeholder="Exact service name, e.g. api"
                className="w-full max-w-full"
              />
            </div>
            <div className="flex min-w-0 flex-col gap-1">
              <span className="text-xs text-muted-foreground">Build</span>
              <FieldSelect
                aria-label="Build"
                value={hasProjectSelection ? binding.buildProjectId : ''}
                options={projectOptions}
                disabled={disabled || isLoading || projectOptions.length === 0}
                placeholder={isLoading ? 'Loading builds...' : 'Select build'}
                onChange={(buildProjectId) =>
                  setBinding(index, publishedRegistryId ? { buildProjectId, pin: undefined } : { buildProjectId })
                }
                className="w-full max-w-full"
              />
              {publishedRegistryId ? (
                <PublishedBuild
                  binding={binding}
                  registryId={publishedRegistryId}
                  disabled={disabled}
                  onChange={(pin) => setBinding(index, { pin })}
                />
              ) : (
                <BuildBindingStatus
                  binding={binding}
                  buildProjectId={binding.buildProjectId}
                  isLoading={isLoading}
                  project={selectedProject}
                  hasProjects={projectOptions.length > 0}
                  hasSuccessfulImage={hasSuccessfulImage}
                  latestStatus={latestRun?.status}
                  latestImageReference={latestImageReference}
                  latestDigest={latestRun?.imageDigest}
                  latestBuildRunId={latestRun?.id}
                />
              )}
            </div>
            <div
              className={`flex items-end justify-between gap-4 self-start ${publishedRegistryId ? '@2xl/form:mt-5' : ''}`}>
              {!publishedRegistryId && (
                <div className="flex flex-col gap-1">
                  <span className="text-xs text-muted-foreground">Redeploy on success</span>
                  <div className="flex h-(--control-height) items-center gap-2">
                    <FieldSwitch
                      aria-label="Redeploy on success"
                      id={`stack-build-redeploy-${index}`}
                      checked={binding.redeployOnBuild ?? false}
                      disabled={disabled || ((duplicating || !automatedOperationsEnabled) && !binding.redeployOnBuild)}
                      onChange={(redeployOnBuild) => setBinding(index, { redeployOnBuild })}
                    />
                    {!automatedOperationsEnabled && !binding.redeployOnBuild && (
                      <LicenseFeatureIndicator edition="Team" />
                    )}
                  </div>
                </div>
              )}
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="h-(--control-height) text-muted-foreground hover:text-destructive"
                disabled={disabled}
                onClick={() => removeBinding(index)}
                aria-label="Remove build image binding"
                title="Remove build image binding">
                <Trash2 className="size-4" />
              </Button>
            </div>
          </div>
        );
      })}

      <Button
        type="button"
        variant="outline"
        className="w-fit"
        disabled={disabled}
        onClick={() =>
          onChange([
            ...bindings,
            {
              serviceName: '',
              buildProjectId: '',
              redeployOnBuild: false,
            },
          ])
        }>
        <Plus className="size-4" />
        {publishedRegistryId ? 'Use a published image' : 'Add Service Binding'}
      </Button>
    </div>
  );
};

const BuildBindingStatus = ({
  binding,
  buildProjectId,
  isLoading,
  project,
  hasProjects,
  hasSuccessfulImage,
  latestStatus,
  latestImageReference,
  latestDigest,
  latestBuildRunId,
}: {
  binding: StackBuildImageBinding;
  buildProjectId?: string | null;
  isLoading?: boolean;
  project?: AuthorizedProject;
  hasProjects: boolean;
  hasSuccessfulImage: boolean;
  latestStatus?: BuildRunStatus;
  latestImageReference?: string;
  latestDigest?: string | null;
  latestBuildRunId?: string | null;
}) => {
  if (isLoading) return null;
  if (!hasProjects)
    return <p className="text-xs text-status-warning-foreground">Create a build project before mapping services.</p>;
  if (buildProjectId && !project)
    return <p className="text-xs text-status-warning-foreground">Selected build is no longer available.</p>;
  if (!project)
    return <p className="text-xs text-muted-foreground">Select the build that produces this service image.</p>;
  if (hasSuccessfulImage) {
    return (
      <BuildImageProvenanceStatus
        value={binding}
        latestImageReference={latestImageReference}
        latestDigest={latestDigest}
        latestBuildRunId={latestBuildRunId}
      />
    );
  }
  if (latestStatus) {
    return (
      <p className="text-xs text-status-warning-foreground">
        Latest run {latestStatus}; this service can deploy after a successful run.
      </p>
    );
  }
  return <p className="text-xs text-muted-foreground">No build image yet; run this build before applying the stack.</p>;
};

export function validateStackBuildImageBindings(value?: Binding[] | null, pinned = false): string | null {
  const bindings = value ?? [];
  if (pinned && bindings.length > 64) return 'Choose at most 64 published images.';
  const serviceNames = new Set<string>();

  for (const binding of bindings) {
    if (pinned && !/^[a-zA-Z0-9._-]{1,128}$/.test(binding.serviceName)) return 'Enter the Compose service name.';
    const serviceName = binding.serviceName?.trim();
    if (!serviceName) return 'Service name is required for each build image binding';
    if (!binding.buildProjectId) return `Build is required for service "${serviceName}"`;

    if (pinned && (!binding.pin?.runId || !binding.pin.reference)) return 'Choose a published build for each service.';
    const normalizedServiceName = pinned ? serviceName : serviceName.toLowerCase();
    if (serviceNames.has(normalizedServiceName)) {
      return `Service "${serviceName}" is mapped more than once`;
    }

    serviceNames.add(normalizedServiceName);
  }

  return null;
}
