import { useState, useCallback } from 'react';
import { Link } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { Copy, Plus, Trash2 } from 'lucide-react';
import { Input } from '@/components/ui/input';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { StateBadge } from '@/components/custom/state-badge';
import type { WorkflowDefinitionView, WorkflowRunView } from '@/api/generated/api.types';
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
      // An edit response may arrive after a deletion or loss of access.
      // Only a creation can introduce a missing entry into the catalog.
      if (!current && definition.version > 1) return previous;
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
  runs,
}: {
  runs: WorkflowRunView[];
  read: ReturnType<typeof useDefinitions>;
  stacks: { id: string; name: string }[];
}) {
  const [search, setSearch] = useState('');
  const filtered = read.data?.data.filter((d) => d.name.toLowerCase().includes(search.trim().toLowerCase()));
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
      <header className="flex flex-wrap items-center gap-2 px-4 py-3">
        <h2 className="font-semibold">Your workflows</h2>
        <Input
          aria-label="Search workflows"
          placeholder="Search workflows…"
          className="mr-auto h-8 w-52"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <Button size="sm" variant="outline" asChild>
          <Link to="?workflow=new&template=stack">
            <CitadelIcons.Stack />
            Back up and deploy
          </Link>
        </Button>
        <Button size="sm" asChild>
          <Link to="?workflow=new">
            <Plus />
            New workflow
          </Link>
        </Button>
      </header>
      {read.isError ? (
        <ResourceReadError error={read.error} refetch={read.refetch} isFetching={read.isFetching} />
      ) : !filtered?.length ? (
        <div className="border-t p-6 text-center text-muted-foreground">
          {read.isPending
            ? 'Loading workflows…'
            : search
              ? 'No matching workflows'
              : 'Start with a blank workflow or use the Back up and deploy template.'}
        </div>
      ) : (
        <div className="overflow-x-auto">
          <table className="w-full whitespace-nowrap text-left text-sm">
            <thead className="border-t bg-muted/20 text-xs text-muted-foreground">
              <tr>
                {['Workflow', 'Trigger', 'Steps', 'Latest run', 'Actions'].map((label) => (
                  <th key={label} className="px-4 py-3 font-medium last:text-right">
                    {label}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {filtered.map((d) => {
                const latest = runs.find((r) => r.definition?.id === d.id);
                return (
                  <tr key={d.id} className="border-t hover:bg-muted/40">
                    <td className="px-4 py-2">
                      <Link to={'?workflow=' + d.id} className="flex items-center gap-2 hover:text-primary">
                        <CitadelIcons.Workflow className="size-4 text-primary" />
                        <div className="max-w-64">
                          <div className="truncate font-medium">{d.name}</div>
                          {d.stackId && (
                            <div className="truncate text-xs text-muted-foreground">
                              {stacks.find((s) => s.id === d.stackId)?.name ?? 'Stack unavailable'}
                            </div>
                          )}
                        </div>
                      </Link>
                    </td>
                    <td className="px-4 py-2">Manual</td>
                    <td className="px-4 py-2">{d.nodes.length}</td>
                    <td className="px-4 py-2">
                      {latest ? (
                        <Link className="flex items-center gap-2 hover:text-primary" to={'?run=' + latest.id}>
                          <StateBadge
                            kind="run"
                            value={latest.status}
                            tone={latest.status === 'Unconfirmed' ? 'warning' : undefined}
                          />
                          <ProfileTimestamp value={latest.startedAt} />
                        </Link>
                      ) : (
                        '—'
                      )}
                    </td>
                    <td className="px-4 py-2">
                      <div className="flex items-center justify-end gap-2">
                        <Button
                          variant="ghost"
                          size="icon"
                          title="Duplicate"
                          aria-label={'Duplicate ' + d.name}
                          asChild>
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
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      <div className="flex flex-wrap items-center gap-1 border-t px-4 py-2 text-xs text-muted-foreground">
        Need a one-time Stack run?{' '}
        <Button variant="link" size="sm" className="h-6 px-1 text-xs" asChild>
          <Link to="?quick=stack">Back up and deploy once</Link>
        </Button>
      </div>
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
    (d) =>
      (!!stackId && d.stackId === stackId) ||
      d.nodes.some((n) => n.kind === 'Deployment' && n.deploymentId === deploymentId),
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
