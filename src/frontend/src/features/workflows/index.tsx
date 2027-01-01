import { type ReactNode } from 'react';
import { Navigate, useSearchParams } from 'react-router';
import { AppContent } from '@/components/custom/app-content';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { useResourceTagFilter } from '@/features/tags/components';
import { filterByText } from '@/lib/resource-search';
import { CitadelIcons } from '@/lib/icons';
import type { RegularResourceComponents } from '@/pages/types';
import { useRead } from '@/lib/hooks';
import { WorkflowDropdownActions, WorkflowGroupActions } from './actions';
import { useDefinitions } from './definitions';
import { WorkflowsTable, type WorkflowRow } from './table';
import { WorkflowRunSubscription } from './hooks/useWorkflowRunsGroup';
import { LinkedRun, QuickRun } from './run-page';

export const WorkflowComponents: RegularResourceComponents<WorkflowRow> = {
  Icon: CitadelIcons.Workflow,
  header: {
    subtitle: 'Connect actions, run workflows and follow their progress.',
    showTagFilter: true,
  },
  emptyState: { description: 'Add a workflow to connect actions and track their runs.' },
  showTaskSheet: false,
  Provider: WorkflowPage,
  Content: WorkflowsTable,
  DropdownActions: WorkflowDropdownActions,
  GroupActions: resourceGroupActions('Workflow', WorkflowGroupActions),
  useData() {
    const { selection, selectedTagNames, filterReady } = useResourceTagFilter();
    const { data, isLoading, error, refetch, isFetching } = useDefinitions(selectedTagNames, filterReady);
    const catalog = useRead('listTags');
    const tags = new Map(catalog.data?.data.tags.map((t) => [t.id, t]));
    const all = data?.data ?? [];
    const items = all.map((d) => ({ ...d, tags: (d.tagIds ?? []).flatMap((id) => tags.get(id) ?? []) }));
    return {
      items,
      total: all.length,
      isLoading: isLoading || !filterReady || (!!selection.size && catalog.isPending),
      error,
      refetch,
      isFetching,
      capabilities: { canRead: true, canWrite: !!data, canExecute: true },
    };
  },
  filterItems: (items, search) =>
    filterByText(items, search, (item) => [
      item.id,
      item.name,
      item.description,
      item.schedule?.cron,
      item.event?.outcome,
    ]),
};

function WorkflowPage({ children }: { children: ReactNode }) {
  const [params] = useSearchParams();
  const run = params.get('run');
  if (run)
    return (
      <>
        <WorkflowRunSubscription.Provider value>{children}</WorkflowRunSubscription.Provider>
        <LinkedRun key={params.toString()} id={run} />
      </>
    );
  if (params.get('quick') === 'stack')
    return (
      <AppContent>
        <QuickRun />
      </AppContent>
    );
  // Preserve shared links created before registration of the Add and Edit routes.
  const id = params.get('workflow');
  const copy = params.get('copy');
  if (id || copy) {
    const query = new URLSearchParams(params);
    query.delete('workflow');
    query.delete('copy');
    if (copy) query.set('duplicateFrom', copy);
    return (
      <Navigate
        replace
        to={{
          pathname: id && id !== 'new' ? '/workflows/edit/' + encodeURIComponent(id) + '/' : '/workflows/add',
          search: query.toString(),
          hash: '#config',
        }}
      />
    );
  }
  return children;
}
