import type { YamlTargets } from './yaml-definition';
import { useMemo } from 'react';
import type { StartWorkflowInput } from '@/api/generated/api.types';
import { registry, nodeTarget, type Node } from './nodes';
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
export function useWorkflowTargets(stacksEnabled: boolean, policiesEnabled: boolean) {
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

export function useNodeTargets(nodes: Node[], eventEnabled = false, yaml?: YamlTargets) {
  const wantsScripts = eventEnabled || nodes.some((n) => n.kind === 'Script');
  const wantsDeployments = nodes.some((n) => n.kind === 'Deployment');
  const scriptRead = useCollectionQuery('listScripts', undefined, {
    enabled: wantsScripts || yaml?.scripts === true,
    structuralSharing: useCollectionStructuralSharing('scripts'),
  });
  const scriptList = useCollectionSubscription({
    groupName: 'scripts',
    eventName: 'ScriptSummaryUpdated',
    field: 'scripts',
    read: scriptRead,
  });
  const deploymentRead = useCollectionQuery('listDeployments', undefined, {
    enabled: wantsDeployments || yaml?.deployments === true,
  });
  const deploymentList = useCollectionSubscription({
    groupName: 'deployments',
    eventName: 'DeploymentInfoUpdated',
    field: 'deployments',
    read: deploymentRead,
  });
  const scriptRows = canShowCachedResource(scriptRead.query.error) ? scriptList : undefined;
  const deploymentRows = canShowCachedResource(deploymentRead.query.error) ? deploymentList : undefined;
  const { names, options } = useMemo(() => {
    const scripts = scriptRows ?? [];
    const deployments = deploymentRows ?? [];
    const scriptOptions = scripts
      .filter((s) => s.enabled && s.capabilities.canExecute)
      .map((s) => ({ label: s.name, value: s.id, icon: registry.Script.Icon }));
    const deploymentOptions = deployments
      .filter((d) => d.capabilities?.canApply && !d.adopted)
      .map((d) => ({
        name: d.name,
        label: [d.name, d.platformName].filter(Boolean).join(' · '),
        value: d.id,
        icon: registry.Deployment.Icon,
      }));
    const options = { scripts: scriptOptions, deployments: deploymentOptions };
    const names = {
      scripts: new Map(scripts.map((s) => [s.id, s.name])),
      deployments: new Map(deployments.map((d) => [d.id, d.name])),
    };
    return { names, options };
  }, [scriptRows, deploymentRows]);
  const failed = [scriptRead.query, deploymentRead.query].find(
    (read, i) => (i === 0 ? wantsScripts : wantsDeployments) && read.isError,
  );
  const pending = (wantsScripts && scriptRead.query.isPending) || (wantsDeployments && deploymentRead.query.isPending);
  const issue = failed ? 'Could not load workflow targets.' : pending ? 'Checking workflow targets…' : undefined;
  function targetIssue(node: Node) {
    const target = nodeTarget(node);
    if (!issue && target && !options[target.spec.catalog].some((o) => o.value === target.id))
      return target.spec.unavailable;
  }
  return { names, options, issue, targetIssue, failed };
}
