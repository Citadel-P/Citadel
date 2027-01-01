import type { YamlTargets } from './yaml-definition';
import { useMemo } from 'react';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { LicenseCapability, type StartWorkflowInput } from '@/api/generated/api.types';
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
export function useWorkflowTargets(stacksEnabled: boolean, policiesEnabled: boolean, nodes: Node[] = []) {
  const wantsActions = nodes.some((node) => node.kind === 'StackAction');
  const stacks = useCollectionQuery(
    'listStacks',
    { query: { catalog: true } },
    { enabled: stacksEnabled || wantsActions },
  );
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
    actionRead: wantsActions ? stacks.query : undefined,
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

export function useNodeTargets(
  nodes: Node[],
  { stackList, actionRead }: ReturnType<typeof useWorkflowTargets>,
  eventEnabled = false,
  yaml?: YamlTargets,
) {
  const wantsScripts = eventEnabled || nodes.some((n) => n.kind === 'Script');
  const { hasCapability } = useLicenseEntitlements();
  const wantsGit = nodes.some((n) => n.kind === 'GitSync');
  const gitRead = useCollectionQuery('listGitRepositories', undefined, {
    enabled: wantsGit || yaml?.gitRepositories === true,
    structuralSharing: useCollectionStructuralSharing('git-repositories'),
  });
  const gitList = useCollectionSubscription({
    groupName: 'git-repositories',
    eventName: 'GitRepositoryInfoUpdated',
    field: 'gitRepositories',
    read: gitRead,
  });
  const gitRows = canShowCachedResource(gitRead.query.error) ? gitList : undefined;
  const wantsBuilds = nodes.some((n) => n.kind === 'Build');
  const buildRead = useCollectionQuery('listBuildProjects', undefined, {
    enabled: wantsBuilds || yaml?.builds === true,
    structuralSharing: useCollectionStructuralSharing('build-projects'),
  });
  const buildList = useCollectionSubscription({
    groupName: 'build-projects',
    eventName: 'BuildProjectInfoUpdated',
    field: 'projects',
    read: buildRead,
  });
  const buildRows = canShowCachedResource(buildRead.query.error) ? buildList : undefined;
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
    const repositories = gitRows ?? [];
    const gitRepositories = repositories
      .filter((r) => r.capabilities.canExecute)
      .map((r) => ({
        name: r.name,
        label: r.name + ' · ' + r.defaultBranch,
        value: r.id,
        icon: registry.GitSync.Icon,
      }));
    const builds = buildRows ?? [];
    const buildOptions = builds
      .filter((b) => b.enabled && b.capabilities?.canApply && !b.archivedAt)
      .map((b) => ({ label: b.name, value: b.id, icon: registry.Build.Icon }));
    const deployments = deploymentRows ?? [];
    const scriptOptions = scripts
      .filter((s) => s.enabled && s.capabilities.canExecute)
      .map((s) => ({
        label: s.name,
        value: s.id,
        icon: registry.Script.Icon,
        contract: s.contract,
        canWrite: s.capabilities.canWrite,
      }));
    const deploymentOptions = deployments
      .filter((d) => d.capabilities?.canApply && !d.adopted)
      .map((d) => ({
        name: d.name,
        label: [d.name, d.platformName].filter(Boolean).join(' · '),
        value: d.id,
        icon: registry.Deployment.Icon,
      }));
    // A previous step can change the Stack state before this step runs.
    // Filter stable permissions and platform support, not current status.
    const actionStacks = stackList
      .filter((s) => s.capabilities?.canExecute && s.platformType === 'Docker' && s.hasApplied)
      .map((s) => ({
        name: s.name,
        label: [s.name, s.platformName].filter(Boolean).join(' · '),
        value: s.id,
        icon: registry.StackAction.Icon,
      }));
    const options = {
      gitRepositories,
      builds: buildOptions,
      scripts: scriptOptions,
      deployments: deploymentOptions,
      actionStacks,
    };
    const names = {
      actionStacks: new Map(stackList.map((s) => [s.id, s.name])),
      gitRepositories: new Map(repositories.map((r) => [r.id, r.name])),
      builds: new Map(builds.map((b) => [b.id, b.name])),
      scripts: new Map(scripts.map((s) => [s.id, s.name])),
      deployments: new Map(deployments.map((d) => [d.id, d.name])),
    };
    return { names, options };
  }, [scriptRows, deploymentRows, gitRows, buildRows, stackList]);
  const reads = [
    ...(wantsGit ? [gitRead.query] : []),
    ...(wantsBuilds ? [buildRead.query] : []),
    ...(wantsScripts ? [scriptRead.query] : []),
    ...(wantsDeployments ? [deploymentRead.query] : []),
    ...(actionRead ? [actionRead] : []),
  ];
  const failed = reads.find((read) => read.isError);
  const pending = reads.some((read) => read.isPending);
  const issue = failed ? 'Could not load workflow targets.' : pending ? 'Checking workflow targets…' : undefined;
  function targetIssue(node: Node) {
    if (node.kind === 'Build') {
      if (
        buildRows?.find((b) => b.id === node.buildProjectId)?.builderKind === 'BuildAgentPool' &&
        !hasCapability(LicenseCapability.ElasticBuildExecution)
      )
        return 'This Build Pool requires Elastic Build Execution.';
    }
    const target = nodeTarget(node);
    if (!issue && target && !options[target.spec.catalog].some((o) => o.value === target.id))
      return target.spec.unavailable;
  }
  return { names, options, issue, targetIssue, failed };
}
