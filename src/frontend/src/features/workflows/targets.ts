import { registry, type Node } from './nodes';
import { canShowCachedResource } from '@/lib/request-error';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionQuery, useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';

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
  return {
    stackList: canShowCachedResource(stacks.query.error) ? (stackList ?? []) : [],
    policyList: canShowCachedResource(policies.query.error) ? (policyList ?? []) : [],
    failed: reads.find((r) => r.isError),
    pending: reads.some((r) => r.isPending),
    refreshTargets: () => Promise.all([stacks.query.refetch(), policies.query.refetch()]),
  };
}

export function useNodeTargets(nodes: Node[], eventEnabled = false, yaml = false) {
  const wantsScripts = eventEnabled || nodes.some((n) => n.kind === 'Script');
  const wantsDeployments = nodes.some((n) => n.kind === 'Deployment');
  const scriptRead = useCollectionQuery('listScripts', undefined, {
    enabled: yaml || wantsScripts,
    structuralSharing: useCollectionStructuralSharing('scripts'),
  });
  const scriptList =
    useCollectionSubscription({
      groupName: 'scripts',
      eventName: 'ScriptSummaryUpdated',
      field: 'scripts',
      read: scriptRead,
    }) ?? [];
  const deploymentRead = useCollectionQuery('listDeployments', undefined, { enabled: yaml || wantsDeployments });
  const deploymentList =
    useCollectionSubscription({
      groupName: 'deployments',
      eventName: 'DeploymentInfoUpdated',
      field: 'deployments',
      read: deploymentRead,
    }) ?? [];
  const scripts = canShowCachedResource(scriptRead.query.error) ? scriptList : [];
  const deployments = canShowCachedResource(deploymentRead.query.error) ? deploymentList : [];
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
  const failed = [scriptRead.query, deploymentRead.query].find(
    (read, i) => (i === 0 ? wantsScripts : wantsDeployments) && read.isError,
  );
  const pending = (wantsScripts && scriptRead.query.isPending) || (wantsDeployments && deploymentRead.query.isPending);
  const issue = failed ? 'Could not load workflow targets.' : pending ? 'Checking workflow targets…' : undefined;
  function targetIssue(node: Node) {
    if (issue) return;
    if (node.kind === 'Script' && !scriptOptions.some((s) => s.value === node.scriptId))
      return 'This Script is unavailable. Choose an enabled Script you can execute.';
    if (node.kind === 'Deployment' && !deploymentOptions.some((d) => d.value === node.deploymentId))
      return 'This Deployment is unavailable. Choose a Deployment you can apply.';
  }
  return { scripts, deployments, scriptOptions, deploymentOptions, issue, targetIssue, failed };
}
