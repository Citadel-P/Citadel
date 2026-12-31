import { registry, type Node } from './nodes';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionQuery, useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';

// Run settings use the full authorized catalogs, independent of filters
// selected on the Stacks and Backup Policies pages.
export function useWorkflowTargets() {
  const stacks = useCollectionQuery('listStacks', { query: { catalog: true } });
  const stackList = useCollectionSubscription({
    groupName: 'stacks',
    eventName: 'StackCatalogUpdated',
    field: 'stacks',
    read: stacks,
  });
  const policies = useCollectionQuery('listBackupPolicies', undefined, {
    structuralSharing: useCollectionStructuralSharing('backup-policies'),
  });
  const policyList = useCollectionSubscription({
    groupName: 'backup-policies',
    eventName: 'BackupPolicyInfoUpdated',
    field: 'policies',
    read: policies,
  });
  const reads = [stacks.query, policies.query];
  return {
    stackList: stackList ?? [],
    policyList: policyList ?? [],
    failed: reads.find((r) => r.isError),
    pending: reads.some((r) => r.isPending),
    refreshTargets: () => Promise.all([stacks.query.refetch(), policies.query.refetch()]),
  };
}

export function useNodeTargets(nodes: Node[]) {
  const wantsScripts = nodes.some((n) => n.kind === 'Script');
  const wantsDeployments = nodes.some((n) => n.kind === 'Deployment');
  const scriptRead = useCollectionQuery('listScripts', undefined, {
    enabled: wantsScripts,
    structuralSharing: useCollectionStructuralSharing('scripts'),
  });
  const scripts =
    useCollectionSubscription({
      groupName: 'scripts',
      eventName: 'ScriptSummaryUpdated',
      field: 'scripts',
      read: scriptRead,
    }) ?? [];
  const deploymentRead = useCollectionQuery('listDeployments', undefined, { enabled: wantsDeployments });
  const deployments =
    useCollectionSubscription({
      groupName: 'deployments',
      eventName: 'DeploymentInfoUpdated',
      field: 'deployments',
      read: deploymentRead,
    }) ?? [];
  const scriptOptions = scripts
    .filter((s) => s.enabled && s.capabilities.canExecute)
    .map((s) => ({ label: s.name, value: s.id, icon: registry.Script.Icon }));
  const deploymentOptions = deployments
    .filter((d) => d.capabilities?.canApply && !d.adopted)
    .map((d) => ({
      label: [d.name, d.platformName].filter(Boolean).join(' · '),
      value: d.id,
      icon: registry.Deployment.Icon,
    }));
  const failed = [scriptRead.query, deploymentRead.query].find(
    (read, i) => (i === 0 ? wantsScripts : wantsDeployments) && read.isError,
  );
  const pending = (wantsScripts && scriptRead.query.isPending) || (wantsDeployments && deploymentRead.query.isPending);
  const missing = nodes.some(
    (n) =>
      (n.kind === 'Script' && !!n.scriptId && !scriptOptions.some((s) => s.value === n.scriptId)) ||
      (n.kind === 'Deployment' && !!n.deploymentId && !deploymentOptions.some((d) => d.value === n.deploymentId)),
  );
  const issue = failed
    ? 'Could not load workflow targets.'
    : pending
      ? 'Checking workflow targets…'
      : missing
        ? 'A Script or Deployment is unavailable. Choose a replacement before saving or running.'
        : undefined;
  return { scripts, deployments, scriptOptions, deploymentOptions, issue, failed };
}
