import { bindingSource } from '@/lib/resource-binding-input';
import { Link } from 'react-router';
import { useMutate } from '@/lib/hooks';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import {
  ResourceBindingKind,
  type ResourceBindingScope,
  ResourceBindingView,
  SecretDefinitionView,
} from '@/api/generated/api.types';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import SortableCell from '@/components/custom/sortable-cell';
import { BindingKindBadge } from './binding-kind-badge';
import { Checkbox } from '@/components/ui/checkbox';
import { DataTable, canSelectPageRows, pageSelectionState } from '@/components/ui/data-table';
import { useSetSelectedResources } from '@/lib/atoms';
import { ActionData } from '@/pages/types';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { KeyRound, Variable } from 'lucide-react';
import { useMemo } from 'react';

const EMPTY_ENTRIES: ResourceBindingView[] = [];
export const ResourceBindingsDataTable = ({
  items,
  workload = false,
  onOverride,
  onRestore,
  target,
  canViewGlobal,
  canTest,
  secrets,
  isLoading,
  actions,
}: {
  target?: Target;
  canViewGlobal?: boolean;
  canTest?: boolean;
  items: ResourceBindingView[];
  workload?: boolean;
  onOverride?: (entry: ResourceBindingView) => void;
  onRestore?: (entry: ResourceBindingView) => void;
  secrets: SecretDefinitionView[];
  isLoading: boolean;
  actions: Record<
    string,
    React.FC<{ resource: ResourceBindingView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >;
}) => {
  const setSelectedResources = useSetSelectedResources<ResourceBindingView>('Binding');
  const definitions = useMemo(() => new Map(secrets.map((secret) => [secret.id, secret])), [secrets]);
  const cols = useMemo(
    () =>
      columns({ definitions, actions, onOverride, onRestore, target, canViewGlobal, canTest }).filter(
        (c) => workload || c.id !== 'scope',
      ),
    [workload, actions, definitions, onOverride, onRestore, target, canViewGlobal, canTest],
  );

  return (
    <DataTable
      columns={cols}
      data={items ?? EMPTY_ENTRIES}
      isLoading={isLoading}
      enableRowSelection={(entry) => !entry.isInherited && !entry.inheritedRevision}
      onSelectionChange={setSelectedResources}
    />
  );
};

const columns = ({
  definitions,
  onOverride,
  onRestore,
  target,
  canViewGlobal,
  canTest,
  actions,
}: {
  target?: Target;
  canViewGlobal?: boolean;
  canTest?: boolean;
  onOverride?: (entry: ResourceBindingView) => void;
  onRestore?: (entry: ResourceBindingView) => void;
  definitions: Map<string, SecretDefinitionView>;
  actions: Record<
    string,
    React.FC<{ resource: ResourceBindingView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >;
}): ColumnDef<StockFeatures, ResourceBindingView>[] => [
  {
    id: 'select',
    header: ({ table }) => (
      <Checkbox
        checked={pageSelectionState(table)}
        disabled={!canSelectPageRows(table)}
        onCheckedChange={(value) => table.toggleAllPageRowsSelected(!!value)}
        aria-label="Select all"
      />
    ),
    cell: ({ row }) => (
      <Checkbox
        disabled={!row.getCanSelect()}
        checked={row.getIsSelected()}
        onCheckedChange={(value) => row.toggleSelected(!!value)}
        aria-label="Select binding"
      />
    ),
    enableSorting: false,
    enableHiding: false,
  },
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <NameCell entry={row.original} />,
    sortFn: (rowA: any, rowB: any): number => rowA.original.name.localeCompare(rowB.original.name),
  },
  {
    accessorKey: 'kind',
    header: ({ column }) => <SortableCell cellName="Type" column={column} />,
    cell: ({ row }) => <BindingKindBadge kind={row.original.kind} />,
    sortFn: (rowA: any, rowB: any): number => rowA.original.kind.localeCompare(rowB.original.kind),
  },
  {
    id: 'source',
    header: 'Source',
    cell: ({ row }) => {
      const s = definitions.get(row.original.secretId ?? '');
      return row.original.secretId ? bindingSource(s) : 'Citadel';
    },
  },
  {
    accessorKey: 'value',
    header: 'Value / Reference',
    enableSorting: false,
    cell: ({ row }) => <ValueCell entry={row.original} definitions={definitions} />,
  },
  {
    id: 'scope',
    header: 'Scope',
    cell: ({ row }) => (row.original.isInherited ? 'Inherited' : row.original.inheritedRevision ? 'Override' : 'Local'),
  },
  {
    id: 'actions',
    cell: ({ row }) => {
      const entry = row.original;
      const definition = definitions.get(entry.secretId ?? '');
      return (
        <div className="flex flex-wrap items-center justify-end gap-2">
          {canViewGlobal && (entry.isInherited || entry.inheritedRevision) && (
            <Button asChild size="sm" variant="link">
              <Link to="/bindings">View global binding</Link>
            </Button>
          )}
          {canTest && definition?.credentialId && <TestSavedSecret id={definition.id} target={target} />}
          {entry.isInherited ? (
            onOverride && (
              <Button type="button" size="sm" variant="outline" onClick={() => onOverride(entry)}>
                Override
              </Button>
            )
          ) : (
            <>
              {entry.inheritedRevision && onRestore && (
                <Button type="button" variant="outline" size="sm" onClick={() => onRestore(entry)}>
                  Restore inherited value
                </Button>
              )}
              <RowActionMenu resource={entry} actions={actions} />
            </>
          )}
        </div>
      );
    },
  },
];

const NameCell = ({ entry }: { entry: ResourceBindingView }) => (
  <div className="flex items-center gap-2 py-2">
    {entry.kind === ResourceBindingKind.Secret ? (
      <KeyRound className="h-3.5 w-3.5 text-muted-foreground" />
    ) : (
      <Variable className="h-3.5 w-3.5 text-muted-foreground" />
    )}
    <span className="font-mono text-xs">{entry.name}</span>
  </div>
);

const ValueCell = ({
  entry,
  definitions,
}: {
  entry: ResourceBindingView;
  definitions: Map<string, SecretDefinitionView>;
}) => {
  if (entry.kind === ResourceBindingKind.Secret) {
    const definition = entry.secretId ? definitions.get(entry.secretId) : undefined;
    const secretName = definition?.providerType === 'InternalEncrypted' ? definition.name : definition?.credentialName;
    return (
      <div className="flex flex-col gap-0.5 py-2">
        <span className="font-mono text-xs">{secretName ?? 'Restricted secret'}</span>
        <span className="font-mono text-xs text-muted-foreground">********</span>
      </div>
    );
  }

  return <span className="font-mono text-xs">{entry.value}</span>;
};

type Target = { scope: ResourceBindingScope; resourceId: string };
function TestSavedSecret({ id, target }: { id: string; target?: Target }) {
  const test = useMutate('testExternalSecret');
  return (
    <Button
      type="button"
      size="sm"
      variant="outline"
      disabled={test.isPending}
      onClick={async () => {
        try {
          const { data } = await test.mutateAsync({ data: { secretId: id }, query: target });
          if (data.success) toast.success(data.message);
          else toast.error(data.message);
        } catch {
          toast.error('Could not verify access. Review the current secret and permissions.');
        }
      }}>
      Test access
    </Button>
  );
}
