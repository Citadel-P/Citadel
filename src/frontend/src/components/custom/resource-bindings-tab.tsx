import { useCallback, useMemo, useState } from 'react';
import { Link } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import { ResourceBindingScope, type ResourceBindingView } from '@/api/generated/api.types';
import type { ResourceResponse } from '@/api/types';
import { TableSelectionScope } from '@/components/ui/table-selection';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogDescription,
  DialogHeader,
  DialogFooter,
} from '@/components/ui/dialog';
import { AddBinding, BindingEditor, type Draft } from '@/features/bindings/editor';
import { useWorkloadReconciliation } from '@/hooks/useWorkloadReconciliation';
import { CitadelIcons } from '@/lib/icons';
import { savedSecretLabel } from '@/lib/resource-binding-input';
import { useMutate, useRead } from '@/lib/hooks';
import { editInPlaceAction, removeEachAction } from './resource-actions';
import { ActionBar } from './action-bar';
import { createActionsBuilder } from './actions-builder';
import { ResourceBindingsDataTable } from './resource-bindings-table';

type Target = {
  scope: ResourceBindingScope.Stack | ResourceBindingScope.Deployment | ResourceBindingScope.SwarmService;
  resourceId: string;
  disabled?: boolean;
};
export function ResourceBindingsTab(props: Target) {
  return <WorkloadBindings key={props.scope + props.resourceId} {...props} />;
}
const empty: ResourceBindingView[] = [];
function WorkloadBindings({ scope, resourceId, disabled }: Target) {
  const args = useMemo(() => ({ scope, resourceId }), [scope, resourceId]);
  const { data, isLoading, error, refetch } = useRead('getResourceBindings', args);
  const definitions = useRead('listSecretDefinitions', { query: args });
  const client = useQueryClient();
  const reconcile = useWorkloadReconciliation(scope, resourceId);
  const [draft, setDraft] = useState<Draft>();
  const [restore, setRestore] = useState<ResourceBindingView>();
  const [filter, setFilter] = useState<'All' | 'Local' | 'Inherited'>('Local');
  const entries = data?.data.effectiveEntries ?? empty;
  const local = data?.data.entries ?? empty;
  const inherited = useMemo(() => entries.filter((e) => e.isInherited), [entries]);
  const rows = filter === 'All' ? entries : filter === 'Local' ? local : inherited;
  const items = useMemo(
    () =>
      rows.map((row) => ({
        ...row,
        capabilities: {
          canRead: true,
          canWrite: !disabled && !row.isInherited,
          canExecute: !disabled && !row.isInherited && !row.inheritedRevision,
        },
      })),
    [rows, disabled],
  );
  const create = useMutate('createResourceBinding');
  const update = useMutate('updateResourceBinding');
  const remove = useMutate('deleteResourceBinding');
  const saved = async (result: ResourceResponse<'getResourceBindings'>, secretChange: boolean) => {
    const queryKey = ['getResourceBindings', args];
    await client.cancelQueries({ queryKey, exact: true });
    client.setQueryData(queryKey, result);
    reconcile();
    void client.invalidateQueries({ queryKey, exact: true });
    void client.invalidateQueries({ queryKey: ['listSecretDefinitions'] });
    if (!secretChange) return;
    void client.invalidateQueries({ queryKey: ['getCredentialUsage'] });
    void client.invalidateQueries({ queryKey: ['listCredentials'] });
  };
  const edit = useCallback((entry: ResourceBindingView) => setDraft({ kind: entry.kind, entry }), []);
  const actions = useMemo(
    () =>
      createActionsBuilder<ResourceBindingView>()
        .addAction(editInPlaceAction(edit, disabled))
        .addAction({
          ...removeEachAction({
            type: 'Binding',
            disabled,
            mutateKey: 'deleteResourceBinding',
            variables: (entry: ResourceBindingView) => ({ ...args, id: entry.id, data: { expected: entry.revision } }),
            useOnRemoved: () => {
              const queryClient = useQueryClient();
              const refresh = useWorkloadReconciliation(scope, resourceId);
              return async () => {
                refresh();
                await queryClient.invalidateQueries({ queryKey: ['getResourceBindings', args] });
                await queryClient.invalidateQueries({ queryKey: ['listSecretDefinitions'] });
              };
            },
            message: (count) => count + ' bindings deleted',
            rejectOnFailure: true,
          }),
          requiredCapabilities: ['canWrite', 'canExecute'],
        })
        .build(),
    [edit, disabled, args, scope, resourceId],
  );
  const canViewGlobal = definitions.data?.data.capabilities.canRead;
  const workload = useMemo(
    () => ({
      target: args,
      canViewGlobal,
      actions: actions.dropdown,
      onOverride: disabled ? undefined : edit,
      onRestore: disabled ? undefined : setRestore,
    }),
    [actions.dropdown, args, canViewGlobal, disabled, edit],
  );
  const sourceLabel = (kind?: ResourceBindingView['inheritedKind'], id?: string | null, revision?: string | null) => {
    if (kind === 'Variable') return 'Citadel variable';
    if (definitions.error || definitions.isFetching) return;
    const secret = definitions.data?.data.secrets.find((s) => s.id === id);
    if (!secret || !revision || secret.revision !== revision) return;
    if (secret.providerType !== 'InternalEncrypted' && !secret.credentialId) return 'Restricted secret';
    return savedSecretLabel(secret);
  };
  const currentLabel = sourceLabel(restore?.kind, restore?.secretId, restore?.secretRevision);
  const inheritedLabel = sourceLabel(
    restore?.inheritedKind,
    restore?.inheritedSecretId,
    restore?.inheritedSecretRevision,
  );
  const restoredSource = entries.find((e) => e.id === restore?.id);
  const stale =
    restoredSource?.revision !== restore?.revision || restoredSource?.inheritedRevision !== restore?.inheritedRevision;
  const refreshSources = () => {
    void refetch();
    void definitions.refetch();
  };
  if (error)
    return (
      <Button variant="outline" type="button" onClick={() => void refetch()}>
        Retry loading bindings
      </Button>
    );
  return (
    <div className="flex w-full flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-sm text-muted-foreground">
          Local bindings take precedence over inherited values.{' '}
          {definitions.data?.data.capabilities.canRead && (
            <Link className="underline" to="/bindings">
              Global Bindings
            </Link>
          )}
        </p>
        <AddBinding disabled={disabled} onAdd={setDraft} />
      </div>
      <div className="flex flex-wrap items-center gap-1">
        {(['All', 'Local', 'Inherited'] as const).map((f) => (
          <Button
            type="button"
            key={f}
            size="sm"
            aria-pressed={filter === f}
            variant={filter === f ? 'secondary' : 'ghost'}
            onClick={() => setFilter(f)}>
            {f} {f === 'All' ? entries.length : f === 'Local' ? local.length : inherited.length}
          </Button>
        ))}
      </div>
      <TableSelectionScope>
        <ResourceBindingsDataTable
          workload={workload}
          canTest={!disabled && definitions.data?.data.capabilities.canWrite}
          items={items}
          secrets={definitions.data?.data.secrets ?? []}
          isLoading={isLoading}
          emptyState={{
            icon: <CitadelIcons.Binding />,
            title: filter === 'All' ? 'No bindings yet' : `No ${filter.toLowerCase()} bindings yet`,
            description:
              filter === 'Inherited'
                ? 'Global bindings appear here unless a local binding overrides them.'
                : 'Local variables and secrets apply only to this workload.',
            action:
              filter === 'Local' && inherited.length > 0 ? (
                <Button type="button" variant="outline" size="sm" onClick={() => setFilter('Inherited')}>
                  View inherited
                </Button>
              ) : (
                filter !== 'Inherited' && !disabled && <AddBinding primary onAdd={setDraft} />
              ),
          }}
        />
        <ActionBar type="Binding" items={items} actions={Object.values(actions.group)} />
      </TableSelectionScope>
      {draft && (
        <BindingEditor
          target={args}
          draft={draft}
          entries={entries}
          secrets={definitions.data?.data.secrets ?? []}
          canChoose={!!definitions.data?.data.capabilities.canWrite}
          disabled={disabled}
          onClose={() => setDraft((current) => (current === draft ? undefined : current))}
          onSave={async (input) => {
            const result = await (input.id ? update : create).savePrivate({ ...args, data: input });
            await saved(result, draft.kind === 'Secret');
          }}
        />
      )}
      {restore && (
        <Dialog open onOpenChange={(open) => !open && setRestore(undefined)}>
          <DialogContent>
            <DialogHeader>
              <DialogTitle>Restore inherited value</DialogTitle>
              <DialogDescription>
                Remove the local {restore.kind.toLowerCase()} for {restore.name} and use the inherited{' '}
                {restore.inheritedKind?.toLowerCase()} on the next deployment.{' '}
                {restore.inheritedKind !== restore.kind &&
                  'The binding type will change. Review linked files before deploying.'}
              </DialogDescription>
            </DialogHeader>
            <dl className="space-y-2 break-all text-sm">
              <div>
                <dt className="text-muted-foreground">Current source</dt>
                <dd>{currentLabel ?? '—'}</dd>
              </div>
              <div>
                <dt className="text-muted-foreground">Inherited source</dt>
                <dd>{inheritedLabel ?? '—'}</dd>
              </div>
            </dl>
            {stale ? (
              <p role="alert" className="text-sm text-destructive">
                The sources changed. Reopen this dialog to review them.
              </p>
            ) : (
              (!currentLabel || !inheritedLabel) &&
              (definitions.isFetching ? (
                <p role="status">Checking sources…</p>
              ) : (
                <Button type="button" variant="outline" onClick={refreshSources}>
                  Refresh sources
                </Button>
              ))
            )}
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => setRestore(undefined)}>
                Cancel
              </Button>
              <Button
                type="button"
                disabled={disabled || remove.isPending || stale || !currentLabel || !inheritedLabel}
                onClick={async () => {
                  try {
                    await saved(
                      await remove.mutateAsync({
                        ...args,
                        id: restore.id,
                        data: { expected: restore.revision, inherited: restore.inheritedRevision },
                      }),
                      restore.kind === 'Secret',
                    );
                    setRestore(undefined);
                  } catch {
                    refreshSources();
                    toast.error('Review the current sources before restoring.');
                  }
                }}>
                Restore inherited value
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </div>
  );
}
