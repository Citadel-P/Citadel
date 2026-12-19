import { useQueryClient } from '@tanstack/react-query';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import type { RealtimeConnection } from '@/lib/realtime-connection';
import { bindingSource, bindingSources } from '@/lib/resource-binding-input';
import { filterByText } from '@/lib/resource-search';
import { ResourceBindingView, ResourceCapabilitiesView } from '@/api/generated/api.types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { CitadelIcons } from '@/lib/icons';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { useRead } from '@/lib/hooks';
import { useCallback, useMemo } from 'react';
import { BindingDropdownActions, BindingGroupActions } from './actions';
import { BindingsAddButton, BindingsTable } from './table';
import { ResourceMultiFilter } from '@/components/custom/resource-filter';
import { Layers, Database } from 'lucide-react';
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

const filters = { type: ['Variable', 'Secret'], source: bindingSources };
function BindingFilters() {
  const [params, setParams] = useSearchParams();
  function filter(key: keyof typeof filters) {
    return {
      options: filters[key].map((value) => ({ value, label: value })),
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
      <ResourceMultiFilter label="Source" icon={Database} {...filter('source')} />
    </>
  );
}
const EMPTY_CAPABILITIES: ResourceCapabilitiesView = { canRead: false, canWrite: false, canExecute: false };

export const BindingComponents: RequiredComponents<ResourceBindingView> = {
  Icon: CitadelIcons.Binding,
  Content: ({ items, actions, isLoading, isFiltered }) => (
    <div className="flex flex-col gap-6">
      <BindingsTable items={items} actions={actions} isLoading={isLoading} isFiltered={isFiltered} />
    </div>
  ),
  DropdownActions: BindingDropdownActions,
  GroupActions: resourceGroupActions('Binding', BindingGroupActions),
  header: {
    title: 'Bindings',
    subtitle: 'Manage global variables and secrets inherited by workloads.',
    showAdd: false,
    Filters: BindingFilters,
    activeFilterParams: ['type', 'source'],
    Extra: BindingsAddButton,
  },
  useData(): ResourceDataHookResult<ResourceBindingView> {
    useGlobalBindingChanges();
    const { data, isLoading, error, refetch, isFetching } = useRead('getGlobalResourceBindings');
    const capabilities = data?.data.capabilities ?? EMPTY_CAPABILITIES;
    const [params] = useSearchParams();
    const definitions = useRead('listSecretDefinitions').data?.data.secrets;
    const entries = useMemo(() => {
      const types = filters.type.filter((t) => params.getAll('type').includes(t));
      const sources = filters.source.filter((t) => params.getAll('source').includes(t));
      const byId = new Map(definitions?.map((s) => [s.id, bindingSource(s)]));
      return (data?.data.entries ?? [])
        .filter(
          (row) =>
            (!types.length || types.includes(row.kind)) &&
            (!sources.length || sources.includes(row.secretId ? (byId.get(row.secretId) ?? 'Restricted') : 'Citadel')),
        )
        .map((entry) => ({ ...entry, capabilities }));
    }, [params, definitions, data?.data.entries, capabilities]);
    return { error, refetch, isFetching, items: entries, isLoading, capabilities };
  },
  filterItems: (items, search) => filterByText(items, search, (item) => [item.name, item.kind, item.value]),
};
