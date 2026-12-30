import { type ReactNode, useCallback, useMemo, useState } from 'react';
import { Link } from 'react-router';
import { Globe } from 'lucide-react';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import { ResourceBindingScope, type ResourceBindingView } from '@/api/generated/api.types';
import type { ResourceResponse } from '@/api/types';
import { TableSelectionScope } from '@/components/ui/table-selection';
import { Button } from '@/components/ui/button';
import { SegmentedControl } from '@/components/ui/segmented-control';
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
import { ResourceBindingsDataTable, type EncryptedFileBinding } from './resource-bindings-table';

type Target = {
  scope: ResourceBindingScope.Stack | ResourceBindingScope.Deployment | ResourceBindingScope.SwarmService;
  resourceId: string;
  disabled?: boolean;
  additionalBindingItem?: ReactNode;
  encryptedFile?: EncryptedFileBinding;
};
export function ResourceBindingsTab(props: Target) {
  return <WorkloadBindings key={props.scope + props.resourceId} {...props} />;
}
const empty: ResourceBindingView[] = [];
const scopeFilters = ['All', 'Local', 'Inherited'] as const;

function WorkloadBindings({ scope, resourceId, disabled, additionalBindingItem, encryptedFile }: Target) {
  const args = useMemo(() => ({ scope, resourceId }), [scope, resourceId]);
  const { data, isLoading, error, refetch } = useRead('getResourceBindings', args);
  const definitions = useRead('listSecretDefinitions', { query: args });
  const client = useQueryClient();
  const reconcile = useWorkloadReconciliation(scope, resourceId);
  const [draft, setDraft] = useState<Draft>();
  const [restore, setRestore] = useState<ResourceBindingView>();
  const [filter, setFilter] = useState<(typeof scopeFilters)[number]>('Local');
  const entries = data?.data.effectiveEntries ?? empty;
  const local = data?.data.entries ?? empty;
  const inherited = useMemo(() => entries.filter((e) => e.isInherited), [entries]);
  const byScope = { All: entries, Local: local, Inherited: inherited };
  const rows = byScope[filter];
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
  const tableItems = useMemo(
    () => (encryptedFile && filter !== 'Inherited' ? [...items, encryptedFile] : items),
    [items, encryptedFile, filter],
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
      actions: actions.dropdown,
      onOverride: edit,
      onRestore: setRestore,
    }),
    [actions.dropdown, args, edit],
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
  const addBinding = !disabled && (
    <AddBinding primary onAdd={setDraft}>
      {additionalBindingItem}
    </AddBinding>
  );
  return (
    <div className="min-w-0 [&_[data-slot=table-container]]:rounded-t-none [&_[data-slot=table-container]]:border-t-0">
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-t-lg border bg-sidebar p-3">
        <SegmentedControl
          aria-label="Binding scope"
          className="h-(--control-height) p-0.5 *:gap-1.5 *:text-xs max-sm:w-full max-sm:*:flex-auto max-sm:*:px-1 sm:*:px-3"
          options={scopeFilters.map((value) => ({
            value,
            label: (
              <>
                {value}{' '}
                <span className="text-muted-foreground tabular-nums">
                  {byScope[value].length + Number(!!encryptedFile && value !== 'Inherited')}
                </span>
              </>
            ),
          }))}
          value={filter}
          onValueChange={(value) => setFilter(value as typeof filter)}
        />
        {(canViewGlobal || !disabled) && (
          <div className="ml-auto flex flex-wrap items-center justify-end gap-2 max-sm:w-full">
            {canViewGlobal && (
              <Button asChild size="sm" variant="ghost" className="max-sm:mr-auto max-sm:has-[>svg]:px-1">
                <Link to="/bindings">
                  <Globe className="max-sm:hidden" />
                  Global Bindings
                </Link>
              </Button>
            )}
            {addBinding}
          </div>
        )}
      </div>
      <TableSelectionScope>
        <ResourceBindingsDataTable
          workload={workload}
          readOnly={!!disabled}
          canTest={!disabled && definitions.data?.data.capabilities.canWrite}
          items={tableItems}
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
                filter !== 'Inherited' && addBinding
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
