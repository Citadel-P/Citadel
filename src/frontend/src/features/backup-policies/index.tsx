import { useMemo } from 'react';
import { useSearchParams } from 'react-router';
import { DatabaseBackup } from 'lucide-react';
import { ResourceMultiFilter } from '@/components/custom/resource-filter';
import { ActionBar } from '@/components/custom/action-bar';
import { Separator } from '@/components/ui/separator';
import { CitadelIcons } from '@/lib/icons';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { BackupPolicyDropdownActions, BackupPolicyGroupActions } from './actions';
import { useBackupPoliciesGroup } from './hooks/useBackupPoliciesGroup';
import { BackupRepositoriesProvider, BackupRepositoriesSection, usePolicyRepositories } from './repositories';
import { BackupPoliciesTable, type BackupPolicyListItem } from './table';
import { BackupPolicyColumnsButton } from './table-columns';

export const BackupPolicyComponents: RequiredComponents<BackupPolicyListItem> = {
  Provider: BackupRepositoriesProvider,
  Icon: CitadelIcons.BackupPolicy,
  Content: ({ items, actions, isLoading }) => (
    <div className="flex flex-col gap-6">
      <BackupPoliciesTable items={items} actions={actions} isLoading={isLoading} />
      <Separator className="bg-border/70" />
      <BackupRepositoriesSection />
    </div>
  ),
  header: {
    joined: true,
    title: 'Backups',
    itemLabel: 'Backup Policies',
    subtitle: 'Manage backup policies and encrypted repositories.',
    showSearch: true,
    showAdd: true,
    showTagFilter: true,
    Extra: () => (
      <>
        <RepositoryFilter />
        <BackupPolicyColumnsButton />
      </>
    ),
    activeFilterParams: ['repository'],
    addButtonTitle: 'Add Backup Policy',
  },
  DropdownActions: BackupPolicyDropdownActions,
  GroupActions: ({ items }) => (
    <ActionBar type="BackupPolicy" items={items} actions={Object.values(BackupPolicyGroupActions)} />
  ),
  useData(): ResourceDataHookResult<BackupPolicyListItem> {
    const { policies, isLoading, capabilities, error, refetch, isFetching } = useBackupPoliciesGroup();
    const { byId, isLoading: loadingRepositories } = usePolicyRepositories();
    const { selected } = useRepositoryFilter();
    const items = useMemo(() => {
      const matches = selected.size ? policies.filter((policy) => selected.has(policy.backupRepositoryId)) : policies;
      return matches.map((policy) => ({
        ...policy,
        repositoryName:
          byId.get(policy.backupRepositoryId)?.repository.name ?? (loadingRepositories ? null : undefined),
      }));
    }, [policies, byId, loadingRepositories, selected]);
    return { error, refetch, isFetching, items, total: policies.length, isLoading, capabilities };
  },
  filterItems: filterBackupPolicies,
};

function filterBackupPolicies(items: BackupPolicyListItem[], search: string) {
  if (!search.trim()) return items;

  const value = search.toLowerCase();
  return items.filter(
    (policy) =>
      policy.name.toLowerCase().includes(value) ||
      policy.repositoryName?.toLowerCase().includes(value) ||
      (policy.description ?? '').toLowerCase().includes(value) ||
      (policy.cron ?? '').toLowerCase().includes(value) ||
      sourceText(policy).toLowerCase().includes(value),
  );
}

function sourceText(policy: BackupPolicyListItem) {
  if (policy.source.$type === 'DockerVolume') return policy.source.volumeName;
  if (policy.source.$type === 'CitadelSystem') return 'citadel backup';
  if (policy.source.$type === 'Deployment') return policy.source.deploymentId;
  return '';
}

function useRepositoryFilter() {
  const [params, setParams] = useSearchParams();
  const selected = useMemo(() => new Set(params.getAll('repository').filter((id) => id.trim())), [params]);
  const onChange = (ids: string[]) =>
    setParams((current) => {
      const next = new URLSearchParams(current);
      next.delete('repository');
      next.delete('page');
      next.delete('cursor');
      ids.forEach((id) => next.append('repository', id));
      return next;
    });
  return { selected, onChange };
}

function RepositoryFilter() {
  const { byId, isLoading } = usePolicyRepositories();
  const { selected, onChange } = useRepositoryFilter();
  if (!byId.size && !selected.size) return null;
  const options = Array.from(byId.values(), ({ repository, Icon }) => ({
    value: repository.id,
    label: repository.name,
    icon: <Icon className="size-3.5 shrink-0" />,
  }));
  for (const id of selected) {
    if (!byId.has(id))
      options.push({
        value: id,
        label: isLoading ? 'Loading…' : 'Unavailable',
        icon: <DatabaseBackup className="size-3.5" />,
      });
  }
  return (
    <ResourceMultiFilter
      label="Repository"
      icon={DatabaseBackup}
      options={options}
      selected={[...selected]}
      onChange={onChange}
    />
  );
}
