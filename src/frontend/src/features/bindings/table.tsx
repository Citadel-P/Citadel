import { SavedSecrets } from './saved-secrets';
import { useEffect, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { ResourceBindingKind, type ResourceBindingView } from '@/api/generated/api.types';
import { useMutate, useRead } from '@/lib/hooks';
import { Button } from '@/components/ui/button';
import { ResourceBindingsDataTable } from '@/components/custom/resource-bindings-table';
import { AddBinding, BindingEditor, type Draft } from './editor';
import {
  BindingDropdownActions,
  dispatchBindingPageAction,
  subscribeBindingPageActions,
  invalidateBindingQueries,
} from './actions';
import type { ActionData } from '@/pages/types';

export function BindingsAddButton() {
  const { data } = useRead('getGlobalResourceBindings');
  if (!data?.data.capabilities.canWrite) return null;
  return (
    <div className="flex flex-wrap gap-2">
      <Button size="sm" variant="outline" onClick={() => dispatchBindingPageAction({ type: 'manage' })}>
        Manage saved secrets
      </Button>
      <AddBinding
        onAdd={({ kind }) =>
          dispatchBindingPageAction({ type: kind === ResourceBindingKind.Variable ? 'add-variable' : 'add-secret-key' })
        }
      />
    </div>
  );
}

export function BindingsTable({
  items,
  isLoading,
  actions,
}: {
  items: ResourceBindingView[];
  isLoading: boolean;
  isFiltered?: boolean;
  actions?: Record<
    string,
    React.FC<{ resource: ResourceBindingView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >;
}) {
  const client = useQueryClient();
  const { data } = useRead('getGlobalResourceBindings');
  const { data: definitions } = useRead('listSecretDefinitions');
  const secrets = definitions?.data.secrets ?? [];
  const create = useMutate('createGlobalResourceBinding');
  const update = useMutate('updateGlobalResourceBinding');
  const [draft, setDraft] = useState<Draft>();
  const [manage, setManage] = useState(false);
  const canWrite = !!data?.data.capabilities.canWrite;
  useEffect(
    () =>
      subscribeBindingPageActions((action) => {
        if (!canWrite) return;
        if (action.type === 'manage') setManage(true);
        else if (action.type === 'edit-entry') setDraft({ entry: action.entry, kind: action.entry.kind });
        else
          setDraft({
            kind: action.type === 'add-variable' ? ResourceBindingKind.Variable : ResourceBindingKind.Secret,
          });
      }),
    [canWrite],
  );
  return (
    <>
      <ResourceBindingsDataTable
        canTest={canWrite}
        items={items}
        secrets={secrets}
        isLoading={isLoading}
        actions={actions ?? BindingDropdownActions}
      />
      {draft && (
        <BindingEditor
          global
          draft={draft}
          entries={data?.data.entries ?? []}
          secrets={secrets}
          disabled={!canWrite}
          canChoose={canWrite}
          onClose={() => setDraft((current) => (current === draft ? undefined : current))}
          onSave={async (input) => {
            const result = await (input.id ? update : create).savePrivate({ data: input });
            const queryKey = ['getGlobalResourceBindings'];
            await client.cancelQueries({ queryKey });
            client.setQueriesData<ResourceResponseGlobal>(
              { queryKey },
              (old) => old && { ...old, data: { ...old.data, ...result.data } },
            );
            void invalidateBindingQueries(client, draft.kind === ResourceBindingKind.Secret);
          }}
        />
      )}
      {manage && canWrite && (
        <SavedSecrets
          onPick={(s) => setDraft({ kind: ResourceBindingKind.Secret, selected: s.id })}
          close={() => setManage(false)}
        />
      )}
    </>
  );
}
type ResourceResponseGlobal = import('@/api/types').ResourceResponse<'getGlobalResourceBindings'>;
