import { useWorkloadDraft } from '@/lib/use-workload-draft';
import { containsCredential } from '@/lib/form-drafts';
import { AlertMessage } from '@/components/custom/alert-message';
import {
  RegistryConfigResponse,
  RegistryKind,
  RegistryOwnerKind,
  RegistryStatus,
  NewRegistry,
  RegistryPatch,
} from '@/api/generated/api.types';
import {
  FormShell,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldSelect,
  FieldTextArea,
  ItemSelector,
} from '@/components/custom/form-builder';
import { Constants } from '@/lib/constants';
import { useState, useMemo } from 'react';
import { useSaveResource } from '@/lib/hooks';
import { DescribedSelect } from '@/components/custom/described-select';
import { CredentialPicker } from '@/features/credentials/picker';
import { useParams } from 'react-router';
import { Globe } from 'lucide-react';
import { DockerIcon, GitHubIcon } from '@/lib/icons';
import { useCreateRegistry, useUpdateRegistry } from '../queries';
import { ResourceTagSelector } from '@/features/tags/components';
import { registrySettings, registryUpdate } from './values';

const registryInfo = {
  DockerHub: {
    icon: DockerIcon,
    label: 'Docker Hub',
    description: 'Private Docker Hub registry',
  },
  GitHub: {
    icon: GitHubIcon,
    label: 'GitHub',
    description: 'GitHub Container Registry (GHCR)',
  },
  Custom: {
    icon: Globe,
    label: 'Custom',
    description: 'Define your own OCI-compatible registry',
  },
} as const;

const registry_status = {
  [RegistryStatus.Active]: {
    label: RegistryStatus.Active,
    description: 'Available for selection and normal use.',
  },
  [RegistryStatus.Deprecated]: {
    label: RegistryStatus.Deprecated,
    description: 'Available for selection, but shown with a warning.',
  },
  [RegistryStatus.Disabled]: {
    label: RegistryStatus.Disabled,
    description: 'Hidden from selection and cannot be used.',
  },
};

const registryOptions = Object.entries(registryInfo).map(([value, info]) => ({ value, ...info }));

const namespaceHints = {
  DockerHub: {
    description: 'Enter the Docker Hub username or organization that owns the images.',
    placeholder: 'acme',
  },
  GitHub: {
    description: 'Enter the GitHub username or organization that owns the packages on ghcr.io.',
    placeholder: 'acme-org',
  },
  Custom: {
    description: 'Limit images to a repository path, or leave blank to allow any path on this host.',
    placeholder: 'team/platform',
  },
};

const RegistryKindSelector = ({ value, onChange, disabled }: any) => (
  <DescribedSelect
    aria-label="Provider"
    value={value}
    onValueChange={onChange}
    options={registryOptions}
    placeholder="Select registry type"
    disabled={disabled}
    className="w-full max-w-lg"
  />
);

type RegistryInput = NewRegistry | RegistryPatch;

export const RegistryForm = ({
  mode,
  resource: latest,
  disabled,
}: {
  mode: 'add' | 'edit';
  resource?: RegistryConfigResponse;
  disabled?: boolean;
}) => {
  const id = useParams().id;
  const [update, setUpdate] = useState<Partial<RegistryInput>>({});

  const { original: baseline, stale } = useWorkloadDraft(
    id,
    { rowVersion: latest?.rowVersion, resource: latest },
    Object.keys(update).length > 0,
  );
  const resource = baseline.resource;
  const { mutateAsync: createRegistry } = useCreateRegistry();
  const { mutateAsync: updateRegistry } = useUpdateRegistry();

  const { save: handleSave, isPending } = useSaveResource<RegistryInput, any>({
    mode,
    basePath: 'registries',
    entityName: 'Container Registry',
    onCreate: (payload) => createRegistry({ data: payload as NewRegistry }),
    onUpdate: () => {
      if (!id) throw new Error('Missing registry ID');
      return updateRegistry({ id, data: registryUpdate(update as RegistryPatch, resource!.rowVersion) });
    },
    onRefresh: () => {
      localStorage.removeItem(`Registry:${id ?? 'new'}`);
    },
  });

  const original: RegistryInput = useMemo(
    () =>
      resource
        ? {
            name: resource.name,
            description: resource.description,
            registryHost: resource.registryHost,
            status: resource.status,
            configuration: resource.configuration,
          }
        : { status: RegistryStatus.Active, configuration: { $type: RegistryKind.DockerHub } },
    [resource],
  );
  const config = update.configuration ?? original.configuration!;
  const provider = config.$type as RegistryKind;
  const host =
    provider === RegistryKind.Custom
      ? (update.registryHost ?? original.registryHost ?? '')
      : provider === RegistryKind.GitHub
        ? 'ghcr.io'
        : 'docker.io';
  const changed =
    !!resource?.authenticated &&
    (provider !== resource.configuration.$type ||
      host !== resource.registryHost ||
      config.nameSpace !== resource.configuration.nameSpace ||
      (config.$type === 'GitHub' &&
        resource.configuration.$type === 'GitHub' &&
        config.ownerKind !== resource.configuration.ownerKind));
  const schema = useMemo(
    () => ({
      '': defineSection<RegistryInput>({
        title: '',
        items: [
          defineField({
            key: 'configuration.$type',
            label: 'Provider',
            description: mode === 'add' ? 'Choose where your container images are hosted.' : undefined,
            required: true,
            disabled: mode === 'edit',
            render: (value, set) => (
              <RegistryKindSelector
                value={value}
                disabled={mode === 'edit'}
                onChange={(v: RegistryKind) =>
                  set({ configuration: registrySettings(v), authentication: undefined, registryHost: undefined })
                }
              />
            ),
          }),
          ...(mode === 'add'
            ? [
                defineGroupField<RegistryInput>({
                  id: 'details',
                  label: 'Details',
                  items: [
                    defineField({
                      key: 'name',
                      label: 'Name',
                      description: 'Use a unique name with 3 to 64 letters, digits, hyphens or underscores.',
                      required: true,
                      validate: (v) =>
                        !new RegExp(Constants.validNameIdentifier).test(v) ? 'Invalid name format' : null,
                      render: (value, set) => (
                        <FieldInput value={value ?? ''} onChange={(v) => set({ name: v })} placeholder="my-registry" />
                      ),
                    }),
                    defineField({
                      key: 'description',
                      label: 'Description',
                      required: false,
                      description: 'Describe what this registry is used for.',
                      render: (val, set) => (
                        <FieldTextArea
                          markdown
                          value={val}
                          placeholder="Private images for production deployments"
                          onChange={(v) => set({ description: v })}
                        />
                      ),
                    }),
                    defineField({
                      key: 'tagIds',
                      label: 'Tags',
                      required: false,
                      description: 'Optional tags for filtering and grouping this registry.',
                      render: (val, set) => (
                        <ResourceTagSelector value={val} disabled={disabled} onChange={(tagIds) => set({ tagIds })} />
                      ),
                    }),
                  ],
                }),
              ]
            : []),

          defineField({
            label: 'Status',
            key: 'status',
            required: true,
            description: 'Control whether this registry is available for selection.',
            render: (val, set) => (
              <ItemSelector
                collection={registry_status}
                value={val}
                onChange={(v: RegistryStatus) => set({ status: v })}
              />
            ),
          }),
        ],
      }),

      Destination: defineSection<RegistryInput>({
        title: 'Destination',
        items: [
          ...(provider === RegistryKind.Custom
            ? [
                defineField<RegistryInput, 'registryHost'>({
                  key: 'registryHost',
                  label: 'Registry host',
                  description: 'Enter the hostname and optional port. Leave out the scheme and repository path.',
                  required: true,
                  validate: (v) => {
                    if (!v) return 'Enter a registry host';
                    return containsCredential(v, 'registryHost')
                      ? 'Remove embedded credentials and select a login below.'
                      : null;
                  },
                  render: (v, set) => (
                    <FieldInput
                      placeholder="registry.example.com:5000"
                      value={v ?? ''}
                      onChange={(registryHost) => set({ registryHost, authentication: undefined })}
                    />
                  ),
                }),
              ]
            : []),
          defineField({
            key: 'configuration.nameSpace',
            label: 'Namespace',
            description: namespaceHints[provider].description,
            required: provider !== RegistryKind.Custom,
            validate: (v) => (provider !== RegistryKind.Custom && !v ? 'Enter the image namespace' : null),
            render: (_, set) => (
              <FieldInput
                value={config.nameSpace ?? ''}
                placeholder={
                  config.$type === 'GitHub' && config.ownerKind === RegistryOwnerKind.User
                    ? 'alex-dev'
                    : namespaceHints[provider].placeholder
                }
                onChange={(nameSpace) =>
                  set({
                    configuration:
                      config.$type === 'Custom'
                        ? { ...config, nameSpace: nameSpace || undefined }
                        : { ...config, nameSpace },
                    authentication: undefined,
                  })
                }
              />
            ),
          }),
          ...(config.$type === 'GitHub'
            ? [
                defineField<RegistryInput, 'configuration'>({
                  key: 'configuration',
                  label: 'Owner type',
                  description: 'Choose User for a personal account or Organization for a GitHub organization.',
                  render: (_, set) => (
                    <FieldSelect
                      value={config.ownerKind}
                      placeholder="Select owner type"
                      options={Object.values(RegistryOwnerKind).map((value) => ({ value, label: value }))}
                      onChange={(v) =>
                        set({
                          configuration: { ...config, ownerKind: v as RegistryOwnerKind },
                          authentication: undefined,
                        })
                      }
                    />
                  ),
                }),
              ]
            : []),
          defineField({
            key: 'authentication',
            label: 'Authentication',
            required: mode === 'add' || changed,
            validate: (v) => (!v && (mode === 'add' || changed) ? 'Choose how to authenticate' : null),
            render: (value, set) => (
              <CredentialPicker
                usage="Registry"
                provider={provider}
                target={host}
                existing={changed ? undefined : resource}
                value={value}
                disabled={disabled}
                onChange={(authentication) => set({ authentication })}
              />
            ),
          }),
        ],
      }),
    }),
    [mode, provider, config, host, resource, changed, disabled],
  );
  return (
    <>
      {stale && !isPending && (
        <AlertMessage type="warning" title="Container Registry changed">
          Copy your edits, then reset the form to load the latest version before saving.
        </AlertMessage>
      )}
      <FormShell
        saveDisabled={stale || (mode === 'edit' && !resource)}
        mode={mode}
        schema={schema}
        original={original}
        update={update}
        setUpdate={setUpdate}
        onSave={handleSave}
        pending={isPending}
        disabled={disabled}
        draftKey={`registry:${id ?? 'new'}`}
        draftVersion={resource?.rowVersion ?? 'new'}
      />
    </>
  );
};
