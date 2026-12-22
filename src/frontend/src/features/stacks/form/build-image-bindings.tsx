import { AuthorizedProject, StackBuildImageBinding, BuildRunStatus } from '@/api/generated/api.types';
import { FieldInput, FieldSwitch, FieldSelect } from '@/components/custom/form-builder';
import { useMemo } from 'react';
import { LicenseFeatureIndicator } from '@/components/custom/license-feature-indicator';
import { Button } from '@/components/ui/button';
import { Plus, Trash2 } from 'lucide-react';
import { BuildImageProvenanceStatus } from '@/features/builds/build-image-provenance-status';

export const StackBuildImageBindingsField = ({
  value,
  projects,
  isLoading,
  disabled,
  automatedOperationsEnabled,
  duplicating,
  onChange,
}: {
  value?: StackBuildImageBinding[] | null;
  projects: AuthorizedProject[];
  isLoading?: boolean;
  disabled?: boolean;
  automatedOperationsEnabled: boolean;
  duplicating: boolean;
  onChange: (value: StackBuildImageBinding[]) => void;
}) => {
  const bindings = value ?? [];
  const projectOptions = useMemo(
    () =>
      projects.map((project) => ({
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
    [projects],
  );

  const setBinding = (index: number, patch: Partial<StackBuildImageBinding>) => {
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
                onChange={(buildProjectId) => setBinding(index, { buildProjectId })}
                className="w-full max-w-full"
              />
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
            </div>
            <div className="flex items-end justify-between gap-4 self-start">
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
        Add Service Binding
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

export function validateStackBuildImageBindings(value?: StackBuildImageBinding[] | null): string | null {
  const bindings = value ?? [];
  const serviceNames = new Set<string>();

  for (const binding of bindings) {
    const serviceName = binding.serviceName?.trim();
    if (!serviceName) return 'Service name is required for each build image binding';
    if (!binding.buildProjectId) return `Build is required for service "${serviceName}"`;

    const normalizedServiceName = serviceName.toLowerCase();
    if (serviceNames.has(normalizedServiceName)) {
      return `Service "${serviceName}" is mapped more than once`;
    }

    serviceNames.add(normalizedServiceName);
  }

  return null;
}
