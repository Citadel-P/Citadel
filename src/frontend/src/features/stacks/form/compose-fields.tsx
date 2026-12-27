import { Folder } from 'lucide-react';
import { LookupResourceType, StackUpdateBehavior, type HostImagesView } from '@/api/generated/api.types';
import { ResourceSelectorField } from '@/components/custom/common';
import {
  defineField,
  defineGroupField,
  type GroupFieldConfig,
  FieldInput,
  ItemSelector,
} from '@/components/custom/form-builder';
import { CitadelIcons } from '@/lib/icons';
import { normalizeGitPath, validateGitPath } from './git-source-fields';
import {
  publishedBindings,
  publishedImages,
  StackBuildImageBindingsField,
  validateStackBuildImageBindings,
} from './build-image-bindings';
import type { StackInput } from './form';

// Host values stay in the private selection until the review is consumed.
type SelectedText = { value: string; onChange: (value: string) => void };

export function composeSettings(items: GroupFieldConfig<StackInput>['items']) {
  return defineGroupField<StackInput>({
    id: 'compose-settings',
    navigation: { icon: Folder },
    label: 'Compose Settings',
    items,
  });
}

export function projectNameField(importing: boolean, host?: SelectedText) {
  return defineField<StackInput>({
    key: 'spec.projectName',
    label: host ? 'Compose project name' : 'Project name',
    inlineDescription: true,
    description: importing ? 'The running project determines the name.' : 'Override the default Compose project name.',
    disabled: importing,
    render: (value, set) => (
      <FieldInput
        value={host ? host.value : value}
        onChange={host?.onChange ?? ((v) => set((prev) => ({ spec: { ...prev.spec!, projectName: v || null } })))}
        id="spec.projectName"
        readOnly={importing}
        className="scroll-mt-24"
        placeholder={host ? 'family_photos' : 'Optional project name'}
      />
    ),
  });
}

export function workingDirectoryField(host?: SelectedText) {
  return defineField<StackInput>({
    key: 'spec.workingDirectory',
    label: host ? 'Working directory' : 'Working Directory',
    description: host
      ? 'Enter . to use the project root for relative paths and the default .env file.'
      : 'Repository path used as the Docker Compose project directory. Defaults to the first compose file folder.',
    validate: host ? undefined : (v) => validateGitPath(v),
    render: (value, set) => (
      <FieldInput
        value={host ? host.value : value}
        onChange={
          host?.onChange ??
          ((v) =>
            set((prev) => ({
              spec: {
                ...prev.spec!,
                $type: 'Git',
                workingDirectory: v ? normalizeGitPath(v) : null,
              } as StackInput['spec'],
            })))
        }
        placeholder={host ? 'Parent of the first file' : 'e.g. stacks/mystack'}
      />
    ),
  });
}

export type ImageFields = { stackId?: string; disabled?: boolean } & (
  | { host: true; value?: HostImagesView | null; onChange: (value?: HostImagesView) => void; unavailable?: string }
  | {
      host: false;
      git: boolean;
      swarm: boolean;
      updatesEnabled: boolean;
      automaticUpdatesEnabled: boolean;
      automated: boolean;
      duplicating: boolean;
    }
);

export function imageAndUpdateFields(options: ImageFields) {
  const git = !options.host && options.git;
  const required = !options.host && !git && options.updatesEnabled;
  const automatic = !options.host && options.automaticUpdatesEnabled;
  const serviceUpdates = !options.host && !git && !options.swarm;
  const requiredLicense = automatic ? undefined : ('Team' as const);
  const disabled = options.disabled || (options.host && !!options.unavailable);
  return [
    defineField<StackInput>({
      key: 'spec.registryId',
      navigation: { icon: CitadelIcons.Registry },
      label: 'Container Registry',
      required,
      disabled,
      validate: (value) =>
        required && !value
          ? 'Select a container registry to enable image update notifications or automatic updates.'
          : null,
      inlineDescription: true,
      description: options.host
        ? (options.unavailable ?? 'Review access to private images with this project.')
        : 'Used to pull private images and check for updates.',
      render: (value, set) => (
        <ResourceSelectorField
          sourceType={LookupResourceType.Stack}
          targetType={LookupResourceType.Registry}
          sourceResourceId={options.stackId}
          selected={options.host ? options.value?.registryId : value}
          disabled={disabled}
          queryEnabled={!options.host || !options.unavailable}
          onSelect={(registry) => {
            if (options.host) {
              if (registry?.id !== options.value?.registryId)
                options.onChange(registry ? { registryId: registry.id, prebuilt: [] } : undefined);
            } else {
              set((prev) => ({ spec: { ...prev.spec!, registryId: registry?.id ?? null } }));
            }
          }}
          placeholder="Select Container Registry"
        />
      ),
    }),
    defineField<StackInput>({
      key: 'spec.buildImageBindings',
      id: 'build_image_bindings',
      navigation: { icon: CitadelIcons.Build },
      label: 'Build Images',
      disabled,
      inlineDescription: true,
      description: options.host
        ? 'Use a specific published build for a service. Citadel leaves the image in the host YAML unchanged.'
        : 'Use the latest successful build as a Compose service’s image.',
      validate: (value) =>
        options.host
          ? validateStackBuildImageBindings(publishedBindings(options.value), true)
          : validateStackBuildImageBindings(value),
      render: (value, set) => {
        if (options.host && !options.value)
          return (
            <p className="text-sm text-muted-foreground">Select a container registry to choose published images.</p>
          );
        return (
          <StackBuildImageBindingsField
            value={options.host ? publishedBindings(options.value) : value}
            publishedRegistryId={options.host ? options.value?.registryId : undefined}
            disabled={disabled}
            automatedOperationsEnabled={!options.host && options.automated}
            duplicating={!options.host && options.duplicating}
            onChange={(buildImageBindings) => {
              if (options.host) {
                if (options.value) options.onChange(publishedImages(options.value.registryId, buildImageBindings));
              } else {
                set((prev) => ({ spec: { ...prev.spec!, buildImageBindings } }));
              }
            }}
          />
        );
      },
    }),
    defineField<StackInput, 'spec.updateBehavior'>({
      key: 'spec.updateBehavior',
      navigation: { icon: CitadelIcons.Updates, enabled: !options.host && options.updatesEnabled },
      disabled: options.host,
      label: 'Auto Update',
      inlineDescription: !git,
      description: options.host
        ? 'Host deployments require manual review. Automatic updates are unavailable.'
        : git
          ? 'Choose how to handle changes to the tracked Git source. Git stacks do not check image tags.'
          : 'Choose how to handle newer registry images for this stack.',
      render: (value, set) => (
        <ItemSelector
          collection={{
            [StackUpdateBehavior.Disabled]: {
              label: 'Disabled',
              description: options.host
                ? 'Host deployments require manual review.'
                : 'Do not check for updates automatically. Manual checks remain available.',
            },
            [StackUpdateBehavior.Notify]: {
              label: 'Notify Only',
              description: 'Report new image or Git source updates, but do not redeploy.',
            },
            [StackUpdateBehavior.ServiceAutoDeploy]: {
              label: 'Auto Deploy Services',
              description: serviceUpdates
                ? 'Redeploy only services with newer images. Available for Standalone Web Editor stacks.'
                : 'Service-only updates require a Standalone Web Editor stack. Use Auto Deploy Stack instead.',
              disabled: !serviceUpdates || !automatic,
              requiredLicense,
            },
            [StackUpdateBehavior.StackAutoDeploy]: {
              label: 'Auto Deploy Stack',
              description: 'Redeploy the entire stack when image or Git source updates are found.',
              disabled: !automatic,
              requiredLicense,
            },
          }}
          value={options.host ? StackUpdateBehavior.Disabled : value}
          disabled={options.host || options.disabled || options.duplicating}
          onChange={(updateBehavior: StackUpdateBehavior) =>
            set((prev) => ({ spec: { ...prev.spec!, updateBehavior } }))
          }
        />
      ),
    }),
  ];
}
