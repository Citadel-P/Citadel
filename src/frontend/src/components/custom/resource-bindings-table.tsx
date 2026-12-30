import { bindingSourceIcon } from '@/lib/icons';
import { bindingSource } from '@/lib/resource-binding-input';
import { useIsMutating } from '@tanstack/react-query';
import { useMutate } from '@/lib/hooks';
import { ownsErrorFeedback } from '@/lib/action-feedback';
import { notifyRequestError } from '@/lib/request-error';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import {
  ResourceBindingKind,
  type ResourceBindingScope,
  ResourceBindingView,
  SecretDefinitionView,
} from '@/api/generated/api.types';
import { DropdownActionButton, RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import SortableCell from '@/components/custom/sortable-cell';
import { BindingKindBadge } from './binding-kind-badge';
import { selectionColumn } from './resource-columns';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { DataTable, type DataTableEmptyState } from '@/components/ui/data-table';
import { useSetSelectedResources } from '@/lib/atoms';
import type { DropdownActionComponent } from '@/pages/types';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import {
  Box,
  CircleHelp,
  FileLock2,
  Globe,
  KeyRound,
  LockKeyhole,
  Replace,
  RotateCcw,
  ShieldCheck,
  Variable,
} from 'lucide-react';
import { useEffect, useMemo, useRef, type ReactNode } from 'react';
import { Badge } from '@/components/ui/badge';

export type BindingTableRow =
  | ResourceBindingView
  | {
      id: string;
      name: string;
      kind: ResourceBindingKind.Secret;
      value: null;
      secretId: string;
      status: 'Saved' | 'Unassigned';
    };

// A file binding uses the workload's versioned save and never participates
// in variable overrides or bulk deletion.
export type EncryptedFileBinding = {
  id: string;
  kind: 'Encrypted file';
  name: string;
  additionalFiles: string[];
  source: ReactNode;
  menu?: ReactNode;
};

type DisplayRow = BindingTableRow | EncryptedFileBinding;

export type GlobalColumns = {
  usage: (row: BindingTableRow) => ReactNode;
  menu: (row: BindingTableRow, secret?: SecretDefinitionView) => ReactNode;
};

type WorkloadColumns = {
  target: Target;
  onOverride: (entry: ResourceBindingView) => void;
  onRestore: (entry: ResourceBindingView) => void;
  actions: Record<string, DropdownActionComponent<ResourceBindingView>>;
};

type BindingTableProps = {
  readOnly: boolean;
  canTest?: boolean;
  secrets: SecretDefinitionView[];
  isLoading: boolean;
  emptyState?: DataTableEmptyState;
} & (
  | { global: GlobalColumns; workload?: never; items: BindingTableRow[] }
  | { workload: WorkloadColumns; global?: never; items: (ResourceBindingView | EncryptedFileBinding)[] }
);

const selectable = (entry: DisplayRow) =>
  entry.kind !== 'Encrypted file' && !('status' in entry) && !entry.isInherited && !entry.inheritedRevision;

export const ResourceBindingsDataTable = ({
  items,
  global,
  workload,
  readOnly,
  canTest,
  secrets,
  isLoading,
  emptyState,
}: BindingTableProps) => {
  const setSelectedResources = useSetSelectedResources<DisplayRow>('Binding');
  const definitions = useMemo(() => new Map(secrets.map((secret) => [secret.id, secret])), [secrets]);
  const showSelection = !readOnly && (!!global || items.some(selectable));
  const cols = useMemo(
    () =>
      columns(global ?? workload, definitions, canTest).filter(
        (c) =>
          (global ? c.id !== 'scope' : c.id !== 'usage') &&
          (showSelection || c.id !== 'select') &&
          (!readOnly || c.id !== 'actions'),
      ),
    [global, workload, readOnly, showSelection, definitions, canTest],
  );

  return (
    <DataTable
      key={String(readOnly)}
      columns={cols}
      mobileColumns={['name']}
      data={items}
      isLoading={isLoading}
      emptyState={emptyState}
      enableRowSelection={(entry) => showSelection && selectable(entry)}
      onSelectionChange={setSelectedResources}
    />
  );
};

const scopeIcons = { Inherited: Globe, Override: Replace, Local: Box };

const columns = (
  mode: GlobalColumns | WorkloadColumns,
  definitions: Map<string, SecretDefinitionView>,
  canTest?: boolean,
): ColumnDef<StockFeatures, DisplayRow>[] => [
  selectionColumn<DisplayRow>((entry) => ('usage' in mode || selectable(entry) ? 'Select binding' : null)),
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
      if (row.original.kind === 'Encrypted file') return row.original.source;
      const s = definitions.get(row.original.secretId ?? '');
      const source = row.original.secretId ? bindingSource(s) : 'Citadel';
      const Icon = bindingSourceIcon(source);
      return Icon ? (
        <span className="inline-flex items-center gap-2">
          <Icon aria-hidden className="size-4 shrink-0" />
          {source}
        </span>
      ) : (
        source
      );
    },
  },
  {
    accessorKey: 'value',
    header: 'usage' in mode ? 'Value / Reference' : 'Value',
    enableSorting: false,
    cell: ({ row }) => <ValueCell entry={row.original} definitions={definitions} global={'usage' in mode} />,
  },
  {
    id: 'usage',
    header: 'Usage',
    cell: ({ row }) => ('usage' in mode && row.original.kind !== 'Encrypted file' ? mode.usage(row.original) : null),
  },
  {
    id: 'scope',
    header: () => (
      <span className="inline-flex items-center gap-1">
        Scope
        <Tooltip>
          <TooltipTrigger aria-label="About binding scope">
            <CircleHelp className="size-3.5" />
          </TooltipTrigger>
          <TooltipContent>Local bindings override global bindings with the same name.</TooltipContent>
        </Tooltip>
      </span>
    ),
    cell: ({ row }) => {
      const entry = row.original;
      if ('status' in entry) return null;
      const label =
        entry.kind === 'Encrypted file'
          ? 'Local'
          : entry.isInherited
            ? 'Inherited'
            : entry.inheritedRevision
              ? 'Override'
              : 'Local';
      const Icon = scopeIcons[label];
      return (
        <span className="inline-flex items-center gap-1.5 text-xs">
          <Icon className="size-3.5 text-muted-foreground" />
          {label}
        </span>
      );
    },
  },
  {
    id: 'actions',
    cell: ({ row }) => {
      const entry = row.original;
      if (entry.kind === 'Encrypted file') return entry.menu ?? null;
      const definition = definitions.get(entry.secretId ?? '');
      if ('menu' in mode)
        return (
          <div className="flex items-center justify-end gap-2">
            {canTest && definition?.global && definition.credentialId && (
              <TestSavedSecret key={definition.revision} id={definition.id} />
            )}
            {mode.menu(entry, definition)}
          </div>
        );
      if ('status' in entry) return null;
      const { actions, onOverride, onRestore, target } = mode;
      const renderMenu = (testAccess?: ReactNode) => (
        <RowActionMenu
          resource={entry}
          contentClassName={entry.inheritedRevision ? 'w-56' : undefined}
          actions={{
            ...(entry.isInherited ? {} : { edit: actions.edit }),
            source: () => (
              <>
                {entry.isInherited && (
                  <DropdownActionButton title="Override" icon={<Replace />} onClick={() => onOverride(entry)} />
                )}
                {entry.inheritedRevision && !entry.isInherited && (
                  <DropdownActionButton
                    title="Restore inherited value"
                    icon={<RotateCcw />}
                    onClick={() => onRestore(entry)}
                  />
                )}
                {testAccess}
              </>
            ),
            ...(selectable(entry) ? { delete: actions.delete } : {}),
          }}
        />
      );
      // Keep the request alive across dropdown unmounts, but discard results after a source change.
      return canTest && definition?.credentialId ? (
        <TestSavedSecret key={definition.revision} id={definition.id} target={target} renderMenu={renderMenu} />
      ) : (
        renderMenu()
      );
    },
  },
];

const NameCell = ({ entry }: { entry: DisplayRow }) => (
  <div className="flex flex-wrap items-center gap-2 py-2">
    {entry.kind === 'Encrypted file' ? (
      <FileLock2 className="size-3.5 text-muted-foreground" />
    ) : entry.kind === ResourceBindingKind.Secret ? (
      <KeyRound className="h-3.5 w-3.5 text-muted-foreground" />
    ) : (
      <Variable className="h-3.5 w-3.5 text-muted-foreground" />
    )}
    <span className="font-mono text-xs break-all">{entry.name}</span>
    {entry.kind === 'Encrypted file' && entry.additionalFiles.length > 0 && (
      <Tooltip>
        <TooltipTrigger asChild>
          <Badge variant="secondary" tabIndex={0} aria-label={entry.additionalFiles.length + ' more files'}>
            +{entry.additionalFiles.length}
          </Badge>
        </TooltipTrigger>
        <TooltipContent className="max-w-xs max-h-56 overflow-y-auto font-mono break-all">
          {entry.additionalFiles.map((path) => (
            <div key={path}>{path}</div>
          ))}
        </TooltipContent>
      </Tooltip>
    )}
    {'status' in entry && <Badge variant="secondary">{entry.status}</Badge>}
  </div>
);

const ValueCell = ({
  global,
  entry,
  definitions,
}: {
  global: boolean;
  entry: DisplayRow;
  definitions: Map<string, SecretDefinitionView>;
}) => {
  if (entry.kind === 'Encrypted file')
    return (
      <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
        <LockKeyhole className="size-3.5" /> Encrypted
      </span>
    );
  if (entry.kind === ResourceBindingKind.Secret) {
    const definition = entry.secretId ? definitions.get(entry.secretId) : undefined;
    const reference =
      global && definition?.credentialId && definition.externalKey
        ? [
            definition.externalPath,
            definition.externalKey,
            definition.externalVersion && 'v' + definition.externalVersion,
          ]
            .filter(Boolean)
            .join(' · ')
        : undefined;
    const secretName = definition?.providerType === 'InternalEncrypted' ? definition.name : definition?.credentialName;
    return (
      <div className="flex flex-col gap-0.5 wrap-anywhere whitespace-normal">
        {secretName !== entry.name && <span className="font-mono text-xs">{secretName ?? 'Restricted secret'}</span>}
        <span className="font-mono text-xs text-muted-foreground break-all">{reference ?? '********'}</span>
      </div>
    );
  }

  return <span className="font-mono text-xs wrap-anywhere whitespace-pre-wrap">{entry.value}</span>;
};

type Target = { scope: ResourceBindingScope; resourceId: string };
function TestSavedSecret({
  id,
  target,
  renderMenu,
}: {
  id: string;
  target?: Target;
  renderMenu?: (action: ReactNode) => ReactNode;
}) {
  const key = { mutationKey: ['testExternalSecret', id, target] };
  const pending = useIsMutating(key) > 0;
  const test = useMutate('testExternalSecret', { ...key, ...ownsErrorFeedback });
  const revision = useRef(0);
  useEffect(
    () => () => {
      revision.current++;
    },
    [id, target?.scope, target?.resourceId],
  );
  const run = async () => {
    const attempt = ++revision.current;
    try {
      const { data } = await test.mutateAsync({ data: { secretId: id }, query: target });
      if (attempt !== revision.current) return;
      if (data.success) toast.success(data.message);
      else toast.error(data.message);
    } catch (error) {
      if (attempt === revision.current) notifyRequestError(error, { title: 'Could not verify access' });
    }
  };
  if (renderMenu)
    return renderMenu(
      <DropdownActionButton title="Test access" icon={<ShieldCheck />} onClick={run} loading={pending} />,
    );
  return (
    <Button type="button" size="sm" variant="outline" disabled={pending} onClick={run}>
      Test access
    </Button>
  );
}
