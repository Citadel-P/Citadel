import { useWorkloadDraft } from '@/lib/use-workload-draft';
import { containsCredential } from '@/lib/form-drafts';
import { AlertMessage } from '@/components/custom/alert-message';
import {
  GitRepositoryConfigResponse,
  NewGitRepository,
  GitRepositoryPatch,
  GitRepositorySyncMode,
  WebhookConfig,
} from '@/api/generated/api.types';
import {
  FormShell,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldSelect,
  FieldTextArea,
} from '@/components/custom/form-builder';
import { useState, useMemo, useCallback, useEffect } from 'react';
import { useMutate, useRead, useSaveResource } from '@/lib/hooks';
import { useParams } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { CredentialPicker, gitDestination } from '@/features/credentials/picker';
import { MonacoEditor, MonacoToArrayEditor } from '@/lib/monaco';
import { WebhookConfigField } from '@/components/custom/webhook-config-field';
import { ResourceTagSelector } from '@/features/tags/components';

type GitRepositoryInput = NewGitRepository | GitRepositoryPatch;

export const GitRepoForm = ({
  mode,
  metadataChanged,
  disabled,
}: {
  mode: 'add' | 'edit';
  metadataChanged?: boolean;
  disabled?: boolean;
}) => {
  const id = useParams().id;
  const queryClient = useQueryClient();
  const [update, setUpdate] = useState<Partial<GitRepositoryInput>>({});

  const { mutateAsync: createGitRepository } = useMutate('createGitRepository');
  const { mutateAsync: updateGitRepository } = useMutate('updateGitRepository');
  const { data: gitRepoCfg } = useRead('getGitRepositoryConfig', { id });

  const latest = gitRepoCfg?.data;
  const { original: baseline, stale } = useWorkloadDraft(
    id,
    { rowVersion: latest?.rowVersion, resource: latest },
    Object.keys(update).length > 0,
  );
  const resource = baseline.resource;

  const original =
    resource ??
    ({
      syncMode: GitRepositorySyncMode.PullInterval,
      syncIntervalMinutes: 5,
      webhook: { enabled: false },
    } as GitRepositoryConfigResponse);
  const currentSyncMode = update.syncMode ?? original.syncMode ?? GitRepositorySyncMode.PullInterval;
  const url = update.url ?? original.url ?? '';
  const destination = gitDestination(url);
  const requiresChoice =
    mode === 'add' ||
    (url !== original.url && (resource?.authenticated || !destination || destination.startsWith('ssh:')));

  const refreshData = useCallback(() => {
    localStorage.removeItem(`GitRepo:${id ?? 'new'}`);
    queryClient.invalidateQueries({ queryKey: ['listGitRepositories'] });
    queryClient.invalidateQueries({ queryKey: ['getGitRepositoryConfig', { id }] });
  }, [id, queryClient]);

  useEffect(() => {
    if (!metadataChanged) return;
    refreshData();
  }, [metadataChanged, refreshData]);

  const { save: handleSave, isPending } = useSaveResource<GitRepositoryInput, any>({
    mode,
    basePath: 'git-repos',
    entityName: 'Repository',
    onCreate: (payload) => createGitRepository({ data: payload as NewGitRepository }),
    onUpdate: async () => {
      if (!id) throw new Error('A resource ID is required to update this resource.');
      // FormShell's merged preview includes read-only config, tags and possibly
      // an opaque credential reference. Only submit fields edited in this form.
      return updateGitRepository({ id, data: { ...update, rowVersion: resource?.rowVersion } });
    },
    onRefresh: refreshData,
  });

  const schema = useMemo(
    () => ({
      '': defineSection<GitRepositoryInput>({
        title: '',
        items: [
          ...(mode === 'add'
            ? [
                defineGroupField<GitRepositoryInput>({
                  id: 'details',
                  label: 'Details',
                  items: [
                    defineField({
                      key: 'name',
                      label: 'Name',
                      required: true,
                      description: 'A unique name to identify this repository.',
                      validate: (v) => (!v ? 'Name is required' : null),
                      render: (val, set) => (
                        <FieldInput value={val} onChange={(v) => set({ name: v })} placeholder="e.g. my-app-repo" />
                      ),
                    }),
                    defineField({
                      key: 'description',
                      label: 'Description',
                      description: 'Optional notes about this repository.',
                      render: (val, set) => (
                        <FieldTextArea
                          markdown
                          value={val}
                          onChange={(v) => set({ description: v || null })}
                          placeholder="Repository description..."
                        />
                      ),
                    }),
                    defineField({
                      key: 'tagIds',
                      label: 'Tags',
                      description: 'Optional tags for filtering and grouping this repository.',
                      render: (val, set) => (
                        <ResourceTagSelector value={val} disabled={disabled} onChange={(tagIds) => set({ tagIds })} />
                      ),
                    }),
                  ],
                }),
              ]
            : []),

          defineGroupField<GitRepositoryInput>({
            id: 'repository',
            label: 'Repository',
            items: [
              defineField({
                key: 'url',
                label: 'Repo url',
                required: true,
                description: 'The repository URL.',
                validate: (v) => {
                  if (!v) return 'Repo url is required';
                  return containsCredential(v, 'url') ? 'Remove embedded credentials and select a login below.' : null;
                },
                render: (val, set) => (
                  <FieldInput
                    value={val}
                    onChange={(v) => {
                      const wasRelative = !gitDestination(val ?? '');
                      const stillRelative = !v?.includes(':') && !v?.startsWith('/');
                      set(wasRelative && stillRelative ? { url: v } : { url: v, authentication: undefined });
                    }}
                    placeholder="e.g. https://github.com/org/repo"
                  />
                ),
              }),
              defineField({
                key: 'defaultBranch',
                label: 'Default Branch',
                required: true,
                description: 'The default branch to use when pulling changes.',
                validate: (v) => (!v ? 'Default branch is required' : null),
                render: (val, set) => (
                  <FieldInput value={val} onChange={(v) => set({ defaultBranch: v })} placeholder="e.g. main" />
                ),
              }),
            ],
          }),

          defineGroupField<GitRepositoryInput>({
            id: 'authentication',
            label: 'Authentication',
            items: [
              defineField({
                key: 'authentication',
                label: 'Access',
                validate: (v) => (!v && requiresChoice ? 'Choose how to authenticate' : null),
                render: (val, set) => (
                  <CredentialPicker
                    usage="Git"
                    target={url}
                    existing={requiresChoice ? undefined : resource}
                    value={val}
                    disabled={disabled}
                    onChange={(authentication) => set({ authentication })}
                  />
                ),
              }),
            ],
          }),

          defineGroupField<GitRepositoryInput>({
            id: 'sync',
            label: 'Sync',
            description: 'Choose how Citadel refreshes the local repository cache.',
            items: [
              defineField({
                key: 'syncMode',
                label: 'Sync mode',
                render: (val, set) => (
                  <FieldSelect
                    value={val ?? GitRepositorySyncMode.PullInterval}
                    onChange={(v) => {
                      const syncMode = v as GitRepositorySyncMode;
                      set({
                        syncMode,
                        syncIntervalMinutes:
                          syncMode === GitRepositorySyncMode.PullInterval
                            ? (update.syncIntervalMinutes ?? original.syncIntervalMinutes ?? 5)
                            : null,
                      });
                    }}
                    placeholder="Select sync mode"
                    options={[
                      { value: GitRepositorySyncMode.PullInterval, label: 'Pull on interval' },
                      { value: GitRepositorySyncMode.Manual, label: 'Manual only' },
                    ]}
                  />
                ),
              }),
              ...(currentSyncMode === GitRepositorySyncMode.PullInterval
                ? [
                    defineField<GitRepositoryInput, 'syncIntervalMinutes'>({
                      key: 'syncIntervalMinutes',
                      label: 'Pull interval',
                      required: true,
                      description: 'How often Citadel checks this repository for changes, in minutes.',
                      validate: (v) =>
                        v === undefined || v === null || v < 1 ? 'Interval must be at least 1 minute' : null,
                      render: (val, set) => (
                        <FieldInput
                          type="number"
                          value={val ?? 5}
                          onChange={(v) => set({ syncIntervalMinutes: v ?? 5 })}
                          placeholder="5"
                        />
                      ),
                    }),
                  ]
                : []),
            ],
          }),

          defineGroupField<GitRepositoryInput>({
            id: 'on_pull',
            label: 'On Pull',
            title: 'On Pull',
            description: 'Run on Core after updating an existing checkout, even when its commit is unchanged.',
            items: [
              defineField({
                key: 'onPull.path',
                disabled,
                label: 'Path',
                render: (val, set) => (
                  <FieldInput
                    value={val}
                    onChange={(v) =>
                      set((prev) => ({
                        onPull: {
                          commands: prev.onPull?.commands ?? original.onPull?.commands ?? [],
                          path: v,
                        },
                      }))
                    }
                    placeholder="Command working directory"
                  />
                ),
              }),
              defineField({
                key: 'onPull.commands',
                disabled,
                label: 'Commands',
                required: false,
                render: (value, set) =>
                  disabled ? (
                    <MonacoEditor value={(value ?? []).join('\n')} readOnly language="string_list" />
                  ) : (
                    <MonacoToArrayEditor
                      value={value}
                      language="string_list"
                      helperText="# Add one shell command per line"
                      onChange={(commands) =>
                        set((prev) => ({
                          onPull: {
                            path: prev.onPull?.path ?? original.onPull?.path ?? './',
                            commands: commands ?? [],
                          },
                        }))
                      }
                    />
                  ),
              }),
            ],
          }),

          defineGroupField<GitRepositoryInput>({
            id: 'on_clone',
            label: 'On Clone',
            title: 'On Clone',
            description: 'Run on Core after a fresh clone. Commands must be safe to run again if the cache is rebuilt.',
            items: [
              defineField({
                key: 'onClone.path',
                disabled,
                label: 'Path',
                render: (val, set) => (
                  <FieldInput
                    value={val}
                    onChange={(v) =>
                      set((prev) => ({
                        onClone: {
                          commands: prev.onClone?.commands ?? original.onClone?.commands ?? [],
                          path: v,
                        },
                      }))
                    }
                    placeholder="Command working directory"
                  />
                ),
              }),
              defineField({
                key: 'onClone.commands',
                disabled,
                label: 'Commands',
                required: false,
                render: (value, set) =>
                  disabled ? (
                    <MonacoEditor value={(value ?? []).join('\n')} readOnly language="string_list" />
                  ) : (
                    <MonacoToArrayEditor
                      value={value}
                      language="string_list"
                      helperText="# Add one shell command per line"
                      onChange={(commands) =>
                        set((prev) => ({
                          onClone: {
                            path: prev.onClone?.path ?? original.onClone?.path ?? './',
                            commands: commands ?? [],
                          },
                        }))
                      }
                    />
                  ),
              }),
            ],
          }),
        ],
      }),
      Advanced: defineSection<GitRepositoryInput>({
        title: 'Advanced',
        items: [
          defineGroupField<GitRepositoryInput>({
            id: 'webhook',
            label: 'Webhook',
            title: 'Webhook',
            description: 'Trigger a repository pull from your Git provider.',
            items: [
              defineField<GitRepositoryInput, 'webhook'>({
                key: 'webhook',
                label: 'Enabled',
                render: (value, set) => (
                  <WebhookConfigField
                    resourceType="repo"
                    resourceId={id}
                    execution="pull"
                    value={(value as WebhookConfig | null) ?? null}
                    defaultBranch={original.defaultBranch}
                    showBranchFilter={false}
                    disabled={disabled}
                    onChange={(webhook) =>
                      set({
                        webhook,
                      })
                    }
                  />
                ),
              }),
            ],
          }),
        ],
      }),
    }),
    [
      mode,
      currentSyncMode,
      url,
      requiresChoice,
      resource,
      original.syncIntervalMinutes,
      original.defaultBranch,
      original.onClone,
      original.onPull,
      update.syncIntervalMinutes,
      id,
      disabled,
    ],
  );

  return (
    <>
      {stale && !isPending && (
        <AlertMessage type="warning" title="Repository changed">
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
        draftKey={`GitRepo:${id ?? 'new'}`}
        draftVersion={resource?.rowVersion ?? 'new'}
      />
    </>
  );
};
