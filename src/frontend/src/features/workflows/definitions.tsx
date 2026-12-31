import { useState, useCallback } from 'react';
import { Link } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { Copy, Plus, Trash2 } from 'lucide-react';
import type { WorkflowDefinitionView } from '@/api/generated/api.types';
import { ConfirmDialog } from '@/components/custom/confirm-delete-dialog';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { resourceQueryKey } from '@/api/dispatch';
import type { ResourceResponse } from '@/api/types';
import { useQueryReconciliation } from '@/hooks/useQueryReconciliation';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { reconcileEventPages } from '@/lib/collection-scope';
import { useMutate, useRead } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';

export function useDefinitions() {
  const client = useQueryClient();
  const invalidate = useCallback(
    (scope?: unknown) => {
      if (scope === 'WorkflowRun') return;
      void reconcileEventPages(client, 'listWorkflowDefinitions', () => true);
    },
    [client],
  );
  useRealtimeGroup({
    groupName: 'workflow-runs',
    setupEventListeners: useCallback((hub) => hub.on('WorkflowRunsChanged', invalidate), [invalidate]),
    removeEventListeners: useCallback((hub) => hub.off('WorkflowRunsChanged', invalidate), [invalidate]),
  });
  return useRead('listWorkflowDefinitions', undefined, { refetchOnWindowFocus: true });
}

// Apply the committed revision immediately. A realtime read may already
// contain a later edit, and a disconnected group needs a fallback read.
export function useCommitDefinition() {
  const client = useQueryClient();
  const reconcile = useQueryReconciliation();
  return async (definition: WorkflowDefinitionView, remove = false) => {
    const queryKey = resourceQueryKey('listWorkflowDefinitions');
    // Never cancel a concurrent membership update for another workflow.
    await client.refetchQueries({ queryKey, fetchStatus: 'fetching', type: 'active' }, { cancelRefetch: false });
    client.setQueryData<ResourceResponse<'listWorkflowDefinitions'>>(queryKey, (previous) => {
      if (!previous) return previous;
      const current = previous.data.find((d) => d.id === definition.id);
      if (current && current.version > definition.version) return previous;
      const data = previous.data.filter((d) => d.id !== definition.id);
      if (!remove) data.push(definition);
      return { ...previous, data: data.sort((a, b) => a.name.localeCompare(b.name)) };
    });
    if (!client.getQueryData(queryKey)) await client.invalidateQueries({ queryKey });
    else await reconcile('workflow-runs', 'listWorkflowDefinitions');
  };
}

export function SavedWorkflows({
  read,
  stacks,
}: {
  read: ReturnType<typeof useDefinitions>;
  stacks: { id: string; name: string }[];
}) {
  const [deleting, setDeleting] = useState<WorkflowDefinitionView>();
  const commit = useCommitDefinition();
  const remove = useMutate('deleteWorkflowDefinition', {
    retry: false,
    onSuccess: async () => {
      if (deleting) await commit(deleting, true);
      setDeleting(undefined);
    },
  });
  return (
    <section className="rounded-lg border text-sm">
      <header className="flex items-center justify-between gap-3 px-4 py-3">
        <h2 className="font-semibold">Your workflows</h2>
        <Button size="sm" asChild>
          <Link to="?workflow=new">
            <Plus />
            New workflow
          </Link>
        </Button>
      </header>
      {read.isError ? (
        <ResourceReadError error={read.error} refetch={read.refetch} isFetching={read.isFetching} />
      ) : (
        read.data?.data.map((d) => (
          <div key={d.id} className="flex items-center gap-2 border-t px-4 py-2 hover:bg-muted/40">
            <CitadelIcons.Workflow className="size-4 text-primary" />
            <Link to={'?workflow=' + d.id} className="min-w-0 flex-1 hover:text-primary">
              <div className="truncate font-medium">{d.name}</div>
              <div className="truncate text-xs text-muted-foreground">
                {stacks.find((s) => s.id === d.stackId)?.name ?? 'Stack unavailable'} · {d.nodes.length}{' '}
                {d.nodes.length === 1 ? 'step' : 'steps'}
              </div>
            </Link>
            <Button variant="ghost" size="icon" title="Duplicate" aria-label={'Duplicate ' + d.name} asChild>
              <Link to={'?copy=' + d.id}>
                <Copy />
              </Link>
            </Button>
            <Button
              variant="ghost"
              size="icon"
              title="Delete"
              aria-label={'Delete ' + d.name}
              onClick={() => setDeleting(d)}>
              <Trash2 />
            </Button>
            <Button size="sm" variant="outline" asChild>
              <Link to={'?workflow=' + d.id}>Open</Link>
            </Button>
          </div>
        ))
      )}
      <ConfirmDialog
        open={!!deleting}
        title={'Delete ' + deleting?.name + '?'}
        description="This removes the saved workflow. Existing runs and their history are preserved."
        confirmLabel="Delete"
        isPending={remove.isPending}
        onOpenChange={(open) => {
          if (!open) setDeleting(undefined);
        }}
        onConfirm={() => deleting && remove.mutate({ id: deleting.id, version: deleting.version })}
      />
    </section>
  );
}

export function WorkflowMembership({ stackId, deploymentId }: { stackId?: string; deploymentId?: string }) {
  const read = useDefinitions();
  const linked = read.data?.data.filter(
    (d) => d.stackId === stackId || d.nodes.some((n) => n.kind === 'Deployment' && n.deploymentId === deploymentId),
  );
  if (read.isError || !linked?.length) return null;
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="icon" className="size-8" aria-label="Linked workflows" title="Linked workflows">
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
            to={'/workflows?workflow=' + d.id}>
            <CitadelIcons.Workflow className="size-4" />
            <span className="truncate">{d.name}</span>
          </Link>
        ))}
      </PopoverContent>
    </Popover>
  );
}
