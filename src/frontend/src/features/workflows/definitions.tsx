import { useCallback } from 'react';
import { Link } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { resourceQueryKey } from '@/api/dispatch';
import type { ResourceResponse } from '@/api/types';
import { useQueryReconciliation } from '@/hooks/useQueryReconciliation';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { reconcileEventPages } from '@/lib/collection-scope';
import { canShowCachedResource } from '@/lib/request-error';
import { useRead } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';

function useDefinitionChanges(enabled: boolean) {
  const client = useQueryClient();
  const invalidate = useCallback(
    (scope?: unknown) => {
      if (scope === 'WorkflowRun') return;
      void reconcileEventPages(client, 'listWorkflowDefinitions', () => true);
      void reconcileEventPages(client, 'getWorkflowDefinition', () => true);
    },
    [client],
  );
  useRealtimeGroup({
    enabled,
    groupName: 'workflow-runs',
    setupEventListeners: useCallback((hub) => hub.on('WorkflowRunsChanged', invalidate), [invalidate]),
    removeEventListeners: useCallback((hub) => hub.off('WorkflowRunsChanged', invalidate), [invalidate]),
  });
}

export function useDefinitions(tags: string[] = [], enabled = true) {
  useDefinitionChanges(enabled);
  return useRead('listWorkflowDefinitions', tags.length ? { query: { tags } } : undefined, {
    enabled,
    refetchOnWindowFocus: true,
  });
}

export function useDefinition(id?: string | null) {
  useDefinitionChanges(!!id);
  return useRead('getWorkflowDefinition', { id: id ?? '' }, { enabled: !!id, refetchOnWindowFocus: true });
}

// Apply the committed revision immediately. A realtime read may already
// contain a later edit, and a disconnected group needs a fallback read.
export function useCommitDefinition() {
  const client = useQueryClient();
  const reconcile = useQueryReconciliation();
  return async (response: ResourceResponse<'getWorkflowDefinition'>) => {
    const { id, version } = response.data;
    const queryKey = resourceQueryKey('getWorkflowDefinition', { id });
    await client.refetchQueries({ queryKey, fetchStatus: 'fetching', type: 'active' }, { cancelRefetch: false });
    if (canShowCachedResource(client.getQueryState(queryKey)?.error)) {
      client.setQueryData<ResourceResponse<'getWorkflowDefinition'>>(queryKey, (previous) =>
        previous && previous.data.version >= version ? previous : response,
      );
    }
    await Promise.all([
      reconcile('workflow-runs', 'listWorkflowDefinitions'),
      reconcile('workflow-runs', 'getWorkflowDefinition', { id }),
    ]);
  };
}

type MembershipTarget =
  | { stackId: string }
  | { deploymentId: string }
  | { gitRepositoryId: string }
  | { buildProjectId: string }
  | { scriptId: string }
  | { backupPolicyId: string };

export function WorkflowMembership(target: MembershipTarget) {
  useDefinitionChanges(true);
  const read = useRead('listWorkflowDefinitions', { query: target }, { refetchOnWindowFocus: true });
  const linked = read.data?.data;
  if (read.isError || !linked?.length) return null;
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          className="size-8 last:mr-2"
          aria-label="Linked workflows"
          title="Linked workflows">
          <CitadelIcons.Workflow />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-72 p-0 text-sm">
        <div className="flex justify-between p-3 font-medium">
          Workflows<span className="text-muted-foreground">{linked.length} linked</span>
        </div>
        {linked.map((d) => (
          <Link
            className="flex items-center gap-2 border-t p-3 hover:bg-muted"
            key={d.id}
            to={'/workflows/edit/' + d.id + '/'}>
            <CitadelIcons.Workflow className="size-4" />
            <span className="truncate">{d.name}</span>
          </Link>
        ))}
      </PopoverContent>
    </Popover>
  );
}
