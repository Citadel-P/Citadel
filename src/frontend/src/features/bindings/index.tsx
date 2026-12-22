import { useQueryClient } from '@tanstack/react-query';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import type { RealtimeConnection } from '@/lib/realtime-connection';
import { bindingSource, bindingSources } from '@/lib/resource-binding-input';
import { filterByText } from '@/lib/resource-search';
import { ResourceBindingKind, ResourceCapabilitiesView } from '@/api/generated/api.types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { bindingSourceIcon, CitadelIcons } from '@/lib/icons';
import { RegularResourceComponents, ResourceDataHookResult } from '@/pages/types';
import { useBindingInventory } from './inventory';
import { useCallback, useMemo } from 'react';
import { BindingGroupActions } from './actions';
import type { BindingTableRow } from '@/components/custom/resource-bindings-table';
import { BindingsAddButton, BindingsTable } from './table';
import { ResourceMultiFilter } from '@/components/custom/resource-filter';
import { Layers, Database, ListFilter } from 'lucide-react';
import { useSearchParams } from 'react-router';

function useGlobalBindingChanges() {
  const client = useQueryClient();
  const refresh = useCallback(() => {
    for (const key of ['getGlobalResourceBindings', 'listSecretDefinitions']) {
      const queryKey = [key];
      void client.cancelQueries({ queryKey, fetchStatus: 'fetching' });
      void client.invalidateQueries({ queryKey });
    }
  }, [client]);
  useRealtimeGroup({
    groupName: 'bindings',
    setupEventListeners: useCallback((hub: RealtimeConnection) => hub.on('GlobalBindingsChanged', refresh), [refresh]),
    removeEventListeners: useCallback(
      (hub: RealtimeConnection) => hub.off('GlobalBindingsChanged', refresh),
      [refresh],
    ),
  });
}

const filters = { type: ['Variable', 'Secret'], source: bindingSources, status: ['Bound', 'Saved', 'Unassigned'] };
function BindingFilters() {
  const [params, setParams] = useSearchParams();
  function filter(key: keyof typeof filters) {
    return {
      options: filters[key].map((value) => {
        const Icon = key === 'source' ? bindingSourceIcon(value) : undefined;
        return { value, label: value, icon: Icon && <Icon aria-hidden className="size-3.5" /> };
      }),
      selected: filters[key].filter((value) => params.getAll(key).includes(value)),
      onChange: (values: string[]) =>
        setParams((current) => {
          const next = new URLSearchParams(current);
          next.delete(key);
          next.delete('page');
          values.forEach((value) => next.append(key, value));
          return next;
        }),
    };
  }
  return (
    <>
      <ResourceMultiFilter label="Type" icon={Layers} {...filter('type')} />
      <ResourceMultiFilter label="Status" icon={ListFilter} {...filter('status')} />
      <ResourceMultiFilter label="Source" icon={Database} {...filter('source')} />
    </>
  );
}
const EMPTY_CAPABILITIES: ResourceCapabilitiesView = { canRead: false, canWrite: false, canExecute: false };

export const BindingComponents: RegularResourceComponents<BindingTableRow> = {
  Icon: CitadelIcons.Binding,
  Content: BindingsTable,
  emptyState: {
    description: 'Global variables and secrets are shared across workloads.',
  },
  GroupActions: resourceGroupActions('Binding', BindingGroupActions),
  header: {
    title: 'Bindings',
    subtitle: 'Manage global variables, saved secrets and their usage across resources.',
    showAdd: false,
    Filters: BindingFilters,
    activeFilterParams: ['type', 'source', 'status'],
    Extra: BindingsAddButton,
  },
  useData(): ResourceDataHookResult<BindingTableRow> {
    useGlobalBindingChanges();
    const { data, isLoading, error, refetch, isFetching } = useBindingInventory();
    const capabilities = error ? EMPTY_CAPABILITIES : (data?.capabilities ?? EMPTY_CAPABILITIES);
    const [params] = useSearchParams();
    const definitions = data?.secrets;
    const entries = useMemo(() => {
      const types = filters.type.filter((t) => params.getAll('type').includes(t));
      const sources = filters.source.filter((t) => params.getAll('source').includes(t));
      const statuses = filters.status.filter((t) => params.getAll('status').includes(t));
      const byId = new Map(definitions?.map((s) => [s.id, s]));
      const bindings = data?.entries ?? [];
      const bound = new Set(bindings.map((row) => row.secretId));
      const rows: BindingTableRow[] = bindings.map((entry) => ({ ...entry, capabilities }));
      for (const secret of definitions ?? []) {
        if (bound.has(secret.id)) continue;
        rows.push({
          id: 'secret-' + secret.id,
          name: secret.name,
          secretId: secret.id,
          kind: ResourceBindingKind.Secret,
          value: null,
          status: secret.global ? 'Saved' : 'Unassigned',
        });
      }
      return rows.filter(
        (row) =>
          (!types.length || types.includes(row.kind)) &&
          (!statuses.length || statuses.includes('status' in row ? row.status : 'Bound')) &&
          (!sources.length || sources.includes(row.secretId ? bindingSource(byId.get(row.secretId)) : 'Citadel')),
      );
    }, [params, definitions, data?.entries, capabilities]);
    return { error, refetch, isFetching, items: entries, isLoading, capabilities };
  },
  filterItems: (items, search) => filterByText(items, search, (item) => [item.name, item.kind, item.value]),
};
