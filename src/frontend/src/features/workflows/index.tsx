import { type ReactNode } from 'react';
import { Navigate, useSearchParams, Link } from 'react-router';
import { AppContent } from '@/components/custom/app-content';
import { Button } from '@/components/ui/button';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { useResourceTagFilter } from '@/features/tags/components';
import { filterByText } from '@/lib/resource-search';
import { CitadelIcons } from '@/lib/icons';
import type { RegularResourceComponents } from '@/pages/types';
import { useRead } from '@/lib/hooks';
import { WorkflowDropdownActions, WorkflowGroupActions } from './actions';
import { useDefinitions } from './definitions';
import { WorkflowsTable, type WorkflowRow } from './table';
import { WorkflowRunPage } from './run-page';

export const WorkflowComponents: RegularResourceComponents<WorkflowRow> = {
  Icon: CitadelIcons.Workflow,
  header: {
    subtitle: 'Connect actions, run workflows and follow their progress.',
    showTagFilter: true,
    Actions: () => (
      <Button size="sm" variant="outline" asChild>
        <Link to="/workflows/add?template=stack">
          <CitadelIcons.Stack />
          Back up and deploy
        </Link>
      </Button>
    ),
  },
  emptyState: { description: 'Start with a blank workflow or use the Back up and deploy template.' },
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
  if (params.has('run') || params.get('quick') === 'stack')
    return (
      <AppContent>
        <WorkflowRunPage key={params.toString()} />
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
