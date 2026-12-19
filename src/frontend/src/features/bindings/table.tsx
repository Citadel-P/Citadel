import { EditSharedSecret, SecretActions } from './saved-secrets';
import { bindingUsage } from './usage';
import { useEffect, useState, useMemo } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { ResourceBindingKind, type SecretDefinitionView } from '@/api/generated/api.types';
import { useMutate } from '@/lib/hooks';
import { useBindingInventory } from './inventory';
import type { ActionData } from '@/pages/types';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import { usePageEmptyState } from '@/components/ui/empty-state';
import {
  ResourceBindingsDataTable,
  type BindingTableRow,
  type GlobalColumns,
} from '@/components/custom/resource-bindings-table';
import { AddBinding, BindingEditor, type Draft } from './editor';
import {
  BindingDropdownActions,
  dispatchBindingPageAction,
  subscribeBindingPageActions,
  invalidateBindingQueries,
} from './actions';

export function BindingsAddButton() {
  const { canWrite } = useBindingInventory();
  if (!canWrite) return null;
  return (
    <AddBinding
      onAdd={({ kind }) =>
        dispatchBindingPageAction({ type: kind === ResourceBindingKind.Variable ? 'add-variable' : 'add-secret-key' })
      }
    />
  );
}

export function BindingsTable({
  items,
  isLoading,
  isFiltered,
}: {
  items: BindingTableRow[];
  isLoading: boolean;
  isFiltered?: boolean;
}) {
  const client = useQueryClient();
  const { data, canWrite } = useBindingInventory();
  const secrets = data?.secrets ?? [];
  const create = useMutate('createGlobalResourceBinding');
  const update = useMutate('updateGlobalResourceBinding');
  const [draft, setDraft] = useState<Draft>();
  const [editing, setEditing] = useState<SecretDefinitionView>();
  const pageEmpty = usePageEmptyState();
  const global = useMemo<GlobalColumns>(
    () => ({
      usage: bindingUsage(data?.entries ?? [], data?.usage ?? []),
      menu: (row, secret) => {
        const standalone = 'status' in row;
        const source = ({ onAction }: { onAction?: (key: string, action?: ActionData) => void }) =>
          secret && (
            <SecretActions
              secret={secret}
              standalone={standalone}
              onConfirm={(action) => onAction?.('confirm', action)}
              onUse={() => setDraft({ kind: ResourceBindingKind.Secret, selected: secret.id })}
              onEdit={() => setEditing(secret)}
            />
          );
        return standalone ? (
          <RowActionMenu contentClassName="w-44" resource={row} actions={{ source }} />
        ) : (
          <RowActionMenu
            contentClassName="w-44"
            resource={row}
            actions={{ edit: BindingDropdownActions.edit, source, delete: BindingDropdownActions.delete }}
          />
        );
      },
    }),
    [data],
  );
  useEffect(
    () =>
      subscribeBindingPageActions((action) => {
        if (!canWrite) return;
        if (action.type === 'edit-entry') setDraft({ entry: action.entry, kind: action.entry.kind });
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
        readOnly={!canWrite}
        canTest={canWrite}
        items={items}
        secrets={secrets}
        isLoading={isLoading}
        emptyState={
          pageEmpty && !isFiltered && canWrite
            ? { ...pageEmpty, action: <AddBinding primary onAdd={setDraft} /> }
            : undefined
        }
        global={global}
      />
      {draft && (
        <BindingEditor
          global
          draft={draft}
          entries={data?.entries ?? []}
          secrets={secrets.filter((s) => s.global)}
          disabled={!canWrite}
          canChoose={canWrite}
          onClose={() => setDraft((current) => (current === draft ? undefined : current))}
          onSave={async (input) => {
            await (input.id ? update : create).savePrivate({ data: input });
            void invalidateBindingQueries(client, draft.kind === ResourceBindingKind.Secret);
          }}
        />
      )}
      {editing && canWrite && (
        <EditSharedSecret
          secret={editing}
          stale={
            !secrets.some(
              (s) =>
                s.id === editing.id &&
                s.global &&
                s.revision === editing.revision &&
                (s.providerType === 'InternalEncrypted' || !!s.credentialId),
            )
          }
          close={() => setEditing(undefined)}
        />
      )}
    </>
  );
}
