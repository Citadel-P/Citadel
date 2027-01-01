import type { YamlTargets } from './yaml-definition';
import { resourceQueryKey } from '@/api/dispatch';
import { useCallback, useEffect } from 'react';
import { useRead } from '@/lib/hooks';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { type LookupTarget } from '@/api/generated/api.types';
import { useQueryClient } from '@tanstack/react-query';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { LicenseCapability, type StartWorkflowInput } from '@/api/generated/api.types';
import { nodeTarget, type Node } from './nodes';
import { canShowCachedResource } from '@/lib/request-error';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionQuery, useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';

export type ReviewedTargets = Pick<
  StartWorkflowInput,
  'stackId' | 'backupPolicyId' | 'stackVersion' | 'backupPolicyVersion'
>;

type Versioned = { id: string; rowVersion: number };

// Changing one selection must not implicitly accept a newer version of the other.
function reviewTargets(
  stacks: Versioned[],
  policies: Versioned[],
  stackId = '',
  backupPolicyId = '',
  previous?: ReviewedTargets,
) {
  return {
    stackId,
    backupPolicyId,
    stackVersion:
      stackId === previous?.stackId ? previous.stackVersion : (stacks.find((s) => s.id === stackId)?.rowVersion ?? 0),
    backupPolicyVersion:
      backupPolicyId === previous?.backupPolicyId
        ? previous.backupPolicyVersion
        : (policies.find((p) => p.id === backupPolicyId)?.rowVersion ?? 0),
  };
}

// Run settings use the full authorized catalogs, independent of filters
// selected on the Stacks and Backup Policies pages.
export function useWorkflowTargets(stacksEnabled: boolean, policiesEnabled: boolean, nodes: Node[] = []) {
  const stacks = useCollectionQuery('listStacks', { query: { catalog: true } }, { enabled: stacksEnabled });
  const stackList = useCollectionSubscription({
    groupName: 'stacks',
    eventName: 'StackCatalogUpdated',
    field: 'stacks',
    read: stacks,
  });
  const policies = useCollectionQuery('listBackupPolicies', undefined, {
    enabled: policiesEnabled,
    structuralSharing: useCollectionStructuralSharing('backup-policies'),
  });
  const policyList = useCollectionSubscription({
    groupName: 'backup-policies',
    eventName: 'BackupPolicyInfoUpdated',
    field: 'policies',
    read: policies,
  });
  const reads = [...(stacksEnabled ? [stacks.query] : []), ...(policiesEnabled ? [policies.query] : [])];
  const visibleStacks = canShowCachedResource(stacks.query.error) ? (stackList ?? []) : [];
  const visiblePolicies = canShowCachedResource(policies.query.error) ? (policyList ?? []) : [];
  return {
    nodes,
    stackList: visibleStacks,
    policyList: visiblePolicies,
    review: (stackId?: string, policyId?: string, previous?: ReviewedTargets) =>
      reviewTargets(visibleStacks, visiblePolicies, stackId, policyId, previous),
    failed: reads.find((r) => r.isError),
    pending: reads.some((r) => r.isPending),
    async refreshTargets({ stackId, backupPolicyId }: ReviewedTargets) {
      const [s, p] = await Promise.all([stacks.query.refetch(), policies.query.refetch()]);
      if (s.isSuccess && p.isSuccess)
        return reviewTargets(s.data.data.stacks, p.data.data.policies, stackId ?? '', backupPolicyId ?? '');
    },
  };
}

export const lookupKinds = {
  scripts: 'Script',
  gitRepositories: 'GitSync',
  builds: 'Build',
  deployments: 'Deployment',
  actionStacks: 'StackAction',
  actionDeployments: 'DeploymentAction',
  containers: 'ContainerAction',
  platforms: 'Platform',
} as const;
export type TargetCatalog = keyof typeof lookupKinds;
export type TargetRefs = Partial<Record<TargetCatalog, string[]>>;
export const targetLabel = (r: LookupTarget) => [r.name, r.platformName || r.defaultBranch].filter(Boolean).join(' · ');
function useReferences(key: TargetCatalog, refs: TargetRefs) {
  const ids = [...new Set(refs[key]?.filter(Boolean))].sort();
  const client = useQueryClient();
  const requested = JSON.stringify(ids);
  const kind = lookupKinds[key];
  const read = useRead(
    'lookupTargets',
    { query: { kind, refs: requested } },
    { enabled: ids.length > 0, staleTime: 15000, refetchOnWindowFocus: true },
  );
  // Applying YAML replaces names with IDs. Reuse the same authorized
  // result when all references resolved without ambiguity.
  const { data, dataUpdatedAt, isSuccess } = read;
  useEffect(() => {
    if (!isSuccess || !data?.data.items.length) return;
    const refs = JSON.stringify(data.data.items.map((item) => item.id).sort());
    if (requested === refs || data.data.items.length !== ids.length) return;
    const key = resourceQueryKey('lookupTargets', { query: { kind, refs } });
    if ((client.getQueryState(key)?.dataUpdatedAt ?? 0) < dataUpdatedAt)
      client.setQueryData(key, data, { updatedAt: dataUpdatedAt });
  }, [client, data, dataUpdatedAt, ids.length, isSuccess, kind, requested]);
  const rows = ids.length && canShowCachedResource(read.error) ? (read.data?.data.items ?? []) : [];
  const options = rows.map((r) => ({
    value: r.id,
    name: r.name,
    label: targetLabel(r),
    status: r.status,
    statusAt: r.statusAt,
    fetchedAt: dataUpdatedAt,
    platformId: r.platformId ?? undefined,
    contract: r.contract ?? undefined,
    canWrite: key === 'scripts',
    builderKind: r.builderKind,
  }));
  return { read: ids.length ? read : undefined, options, names: new Map(rows.map((r) => [r.id, r.name])) };
}

function useTargetChanges(kind: string, groupName: string, event: string, ids?: string[]) {
  const client = useQueryClient();
  const key = JSON.stringify(ids);
  const refresh = useCallback(
    (row?: { id?: string }) => {
      if (row?.id && !(JSON.parse(key ?? '[]') as string[]).includes(row.id)) return;
      void client.invalidateQueries({ queryKey: ['lookupTargets', { query: { kind } }] });
    },
    [client, kind, key],
  );
  useRealtimeGroup({
    enabled: !!ids?.length,
    groupName,
    setupEventListeners: useCallback((h) => h.on(event, refresh), [event, refresh]),
    removeEventListeners: useCallback((h) => h.off(event, refresh), [event, refresh]),
  });
}

export function useNodeTargets(nodes: Node[], eventScript?: string, yaml?: YamlTargets) {
  const { hasCapability } = useLicenseEntitlements();
  const refs: TargetRefs = { ...yaml?.refs };
  function add(key: TargetCatalog, id: string) {
    if (id) refs[key] = [...(refs[key] ?? []), id];
  }
  if (eventScript) add('scripts', eventScript);
  for (const node of nodes) {
    const target = nodeTarget(node);
    if (target) add(target.spec.catalog, target.id);
    if (node.kind === 'ContainerAction') add('platforms', node.platformId);
  }
  useTargetChanges('Script', 'scripts', 'ScriptSummaryUpdated', refs.scripts);
  useTargetChanges('GitSync', 'git-repositories', 'GitRepositoryInfoUpdated', refs.gitRepositories);
  useTargetChanges('Build', 'build-projects', 'BuildProjectInfoUpdated', refs.builds);
  useTargetChanges('Deployment', 'deployments', 'DeploymentInfoUpdated', refs.deployments);
  useTargetChanges('DeploymentAction', 'deployments', 'DeploymentInfoUpdated', refs.actionDeployments);
  useTargetChanges('StackAction', 'stacks', 'StackCatalogUpdated', refs.actionStacks);
  const sources = {
    scripts: useReferences('scripts', refs),
    deployments: useReferences('deployments', refs),
    gitRepositories: useReferences('gitRepositories', refs),
    builds: useReferences('builds', refs),
    actionStacks: useReferences('actionStacks', refs),
    actionDeployments: useReferences('actionDeployments', refs),
    platforms: useReferences('platforms', refs),
    containers: useReferences('containers', refs),
  };
  function fields<K extends 'options' | 'names'>(field: K) {
    return Object.fromEntries(Object.entries(sources).map(([key, source]) => [key, source[field]])) as Record<
      TargetCatalog,
      ReturnType<typeof useReferences>[K]
    >;
  }
  const options = fields('options');
  const names = fields('names');
  const reads = Object.values(sources).flatMap((s) => (s.read ? [s.read] : []));
  const failed = reads.find((read) => read.isError);
  const pending = reads.some((read) => read.isPending);
  const issue = failed ? 'Could not load workflow targets.' : pending ? 'Checking workflow targets…' : undefined;
  function targetIssue(node: Node) {
    if (node.kind === 'Build') {
      if (
        options.builds.find((b) => b.value === node.buildProjectId)?.builderKind === 'BuildAgentPool' &&
        !hasCapability(LicenseCapability.ElasticBuildExecution)
      )
        return 'This Build Pool requires Elastic Build Execution.';
    }
    const target = nodeTarget(node);
    if (
      !issue &&
      target &&
      !options[target.spec.catalog].some(
        (o) =>
          o.value === target.id &&
          (node.kind !== 'ContainerAction' ||
            (node.platformId === o.platformId && names.platforms.has(node.platformId))),
      )
    )
      return target.spec.unavailable;
  }
  return { names, options, issue, targetIssue, failed };
}
