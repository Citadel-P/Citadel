import { CitadelIcons } from '@/lib/icons';
import { Terminal, ClipboardList, RefreshCw } from 'lucide-react';
import { useWorkloadDraft } from '@/lib/use-workload-draft';
import { containsCredential } from '@/lib/form-drafts';
import { AlertMessage } from '@/components/custom/alert-message';
import {
  GitRepositoryConfigResponse,
  RepoCommand,
  NewGitRepository,
  GitRepositoryPatch,
  GitRepositorySyncMode,
  WebhookConfig,
} from '@/api/generated/api.types';
import {
  formEditorClass,
  FieldSegmentedControl,
  FieldNumber,
  FormShell,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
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

function commandGroup(
  key: 'onPull' | 'onClone',
  label: string,
  description: string,
  original: RepoCommand | null | undefined,
  disabled?: boolean,
) {
  return defineGroupField<GitRepositoryInput>({
    id: key === 'onPull' ? 'on_pull' : 'on_clone',
    navigation: { icon: Terminal },
    label,
    title: label,
    description,
    items: [
      defineField({
        key: `${key}.path`,
        disabled,
        label: 'Path',
        render: (val, set) => (
          <FieldInput
            value={val}
            onChange={(v) =>
              set((prev) => ({
                [key]: {
                  commands: prev[key]?.commands ?? original?.commands ?? [],
                  path: v,
                },
              }))
            }
            placeholder="Command working directory"
          />
        ),
      }),
      defineField({
        key: `${key}.commands`,
        disabled,
        label: 'Commands',
        required: false,
        render: (value, set) =>
          disabled ? (
            <MonacoEditor
              className={formEditorClass}
              value={(value ?? []).join('\n')}
              readOnly
              language="string_list"
            />
          ) : (
            <MonacoToArrayEditor
              className={formEditorClass}
              value={value}
              language="string_list"
              helperText="# Add one shell command per line"
              onChange={(commands) =>
                set((prev) => ({
                  [key]: {
                    path: prev[key]?.path ?? original?.path ?? './',
                    commands: commands ?? [],
                  },
                }))
              }
            />
          ),
      }),
    ],
  });
}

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
    entityName: 'Git Repository',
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
      general: defineSection<GitRepositoryInput>({
        title: '',
        items: [
          ...(mode === 'add'
            ? [
                defineGroupField<GitRepositoryInput>({
                  id: 'details',
                  navigation: { icon: ClipboardList },
                  label: 'Details',
                  items: [
                    defineField({
                      key: 'name',
                      label: 'Name',
                      required: true,
                      inlineDescription: true,
                      description: 'A unique name to identify this repository.',
                      validate: (v) => (!v ? 'Name is required' : null),
                      render: (val, set) => (
                        <FieldInput value={val} onChange={(v) => set({ name: v })} placeholder="e.g. my-app-repo" />
                      ),
                    }),
                    defineField({
                      key: 'description',
                      label: 'Description',
                      render: (val, set) => (
                        <FieldTextArea
                          markdown
                          value={val}
                          onChange={(v) => set({ description: v || null })}
                          placeholder="Git repository description..."
                        />
                      ),
                    }),
                    defineField({
                      key: 'tagIds',
                      label: 'Tags',
                      render: (val, set) => (
                        <ResourceTagSelector
                          showAddLabel
                          value={val}
                          disabled={disabled}
                          onChange={(tagIds) => set({ tagIds })}
                        />
                      ),
                    }),
                  ],
                }),
              ]
            : []),

          defineGroupField<GitRepositoryInput>({
            id: 'repository',
            navigation: { icon: CitadelIcons.GitRepository },
            label: 'Git Repository',
            items: [
              defineField({
                key: 'url',
                label: 'Repository URL',
                required: true,
                inlineDescription: true,
                description: 'Enter the clone URL or a path relative to the credential’s Git host.',
                validate: (v) => {
                  if (!v) return 'Repository URL is required';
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
                inlineDescription: true,
                description: 'The default branch to use when pulling changes.',
                validate: (v) => (!v ? 'Default branch is required' : null),
                render: (val, set) => (
                  <FieldInput value={val} onChange={(v) => set({ defaultBranch: v })} placeholder="e.g. main" />
                ),
              }),
            ],
          }),

          defineField({
            key: 'authentication',
            navigation: { icon: CitadelIcons.Credential },
            label: 'Authentication',
            required: requiresChoice,
            validate: (v) => (!v && requiresChoice ? 'Choose how to authenticate' : null),
            render: (value, set) => (
              <CredentialPicker
                usage="Git"
                target={url}
                existing={requiresChoice ? undefined : resource}
                value={value}
                disabled={disabled}
                onChange={(authentication) => set({ authentication })}
              />
            ),
          }),

          defineGroupField<GitRepositoryInput>({
            id: 'sync',
            navigation: { icon: RefreshCw },
            label: 'Sync',
            description: 'Choose how Citadel refreshes the local repository cache.',
            items: [
              defineField({
                key: 'syncMode',
                label: 'Sync mode',
                render: (val, set) => (
                  <FieldSegmentedControl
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
                      inlineDescription: true,
                      description: 'Minutes between checks.',
                      validate: (v) =>
                        v === undefined || v === null || v < 1 ? 'Interval must be at least 1 minute' : null,
                      render: (val, set) => (
                        <FieldNumber
                          unit="min"
                          min={1}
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

          commandGroup(
            'onPull',
            'On Pull',
            'Run on Core after updating an existing checkout, even when its commit is unchanged.',
            original.onPull,
            disabled,
          ),
          commandGroup(
            'onClone',
            'On Clone',
            'Run on Core after a fresh clone. Commands must be safe to run again if the cache is rebuilt.',
            original.onClone,
            disabled,
          ),
        ],
      }),
      Advanced: defineSection<GitRepositoryInput>({
        title: 'Advanced',
        items: [
          defineGroupField<GitRepositoryInput>({
            id: 'webhook',
            navigation: { icon: CitadelIcons.Webhook },
            label: 'Webhook',

            items: [
              defineField<GitRepositoryInput, 'webhook'>({
                key: 'webhook',
                label: 'Webhook',
                inlineDescription: true,
                description: 'Trigger a repository pull from your Git provider.',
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
        <AlertMessage type="warning" title="Git Repository changed">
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
