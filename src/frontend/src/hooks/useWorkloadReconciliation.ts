import type { ConfigFile } from '@/api/generated/api.types';
import type { QueryClient } from '@tanstack/react-query';
import { useCallback } from 'react';
import { useQueryReconciliation } from './useQueryReconciliation';

type WorkloadScope = 'Deployment' | 'SwarmService' | 'Stack';

function bindingQueries(scope: WorkloadScope, id: string) {
  return [
    ['lookup', { query: { TargetResourceType: 'ResourceBinding', SourceResourceType: scope, SourceResourceId: id } }],
    ['getResourceBindings', { scope, resourceId: id }],
    ['listSecretDefinitions', { query: { scope, resourceId: id } }],
  ] as const;
}

// The detail snapshot carries the workload, not its actor-specific binding lookup.
export function refreshWorkloadBindings(
  client: QueryClient,
  scope: WorkloadScope,
  id: string,
  invalidated: boolean,
  importedMappings?: string[] | null,
) {
  // Imports require a bare key. It may already be mapped when a scoped value overrides an inherited one.
  if (!invalidated && !importedMappings?.some((mapping) => /^[A-Za-z_][A-Za-z0-9_]*$/.test(mapping.trim()))) return;
  for (const queryKey of bindingQueries(scope, id)) {
    void client.cancelQueries({ queryKey, fetchStatus: 'fetching' });
    void client.invalidateQueries({ queryKey });
  }
}

// Only the authorized configuration read includes filesPending.
export function refreshWorkloadConfig(
  client: QueryClient,
  queryKey: readonly unknown[],
  version: number,
  previousVersion?: number,
) {
  const state = client.getQueryState<{ data: { rowVersion: number } }>(queryKey);
  if (!state) return;
  const knownVersion = state.data?.data.rowVersion ?? previousVersion;
  if (knownVersion !== undefined && version <= knownVersion) return;
  // An initial GET may have started before this update and would otherwise install stale configuration.
  if (state.fetchStatus === 'fetching') {
    if (previousVersion === version) return;
    void client.cancelQueries({ queryKey });
  }
  void client.invalidateQueries({ queryKey });
}

function reconcileStack(
  reconcile: ReturnType<typeof useQueryReconciliation>,
  stackId: string,
  change: 'runtime' | 'updates' | 'settings',
) {
  const group = 'stack:' + stackId;
  void reconcile(group, 'getStack', { stackId });
  void reconcile(group, 'getStackConfig', { stackId });
  if (change !== 'updates') void reconcile(group, 'getStackDrift', { stackId });
  if (change === 'runtime') void reconcile('stack-info:' + stackId, 'getContainersData', { stackId });
}

// The catalog, Stack details and Services tab join independently. After a
// deletion only the catalog remains, so there are no IDs to read.
export function useStackReconciliation() {
  const reconcile = useQueryReconciliation();
  return useCallback(
    (ids: readonly string[] = [], change: 'runtime' | 'updates' = 'runtime') => {
      void reconcile('stacks', 'listStacks');
      for (const id of new Set(ids)) reconcileStack(reconcile, id, change);
    },
    [reconcile],
  );
}

// Live groups own updates. Fall back only for the affected resource when its group is unavailable.
export function useWorkloadReconciliation(scope: WorkloadScope, id?: string) {
  const reconcile = useQueryReconciliation();
  return useCallback(
    (imported = false) => {
      if (!id) return;
      if (scope === 'Stack') {
        void reconcile('stacks', 'listStacks');
        reconcileStack(reconcile, id, 'settings');
        return;
      }
      const group = scope === 'Deployment' ? 'deployment:' + id : 'swarm-service:' + id;
      if (scope === 'Deployment') {
        void reconcile(group, 'getDeployment', { deploymentId: id });
        void reconcile(group, 'getDeploymentConfig', { deploymentId: id });
      } else {
        void reconcile(group, 'getManagedSwarmService', { id });
      }
      if (imported) {
        for (const [operation, args] of bindingQueries(scope, id)) void reconcile(group, operation, args);
      }
    },
    [scope, id, reconcile],
  );
}

// Live snapshots carry immutable revision IDs. Reuse bodies from the authorized
// detail read only while the same revision is still referenced.
export function mergeConfigFiles(current?: ConfigFile[] | null, metadata?: ConfigFile[] | null) {
  return (
    metadata?.map((file) => {
      if (!file.revision || file.content != null) return file;
      const saved = current?.find((item) => item.revision === file.revision);
      return saved ? { ...file, content: saved.content, bindings: saved.bindings } : file;
    }) ?? metadata
  );
}
