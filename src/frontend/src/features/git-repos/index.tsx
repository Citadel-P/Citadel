import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { GitReposTable } from './table';
import { AuthorizedGitRepositoryView } from '@/api/generated/api.types';
import { GitRepoDropdownActions, GitRepoGroupActions } from './actions';
import { ActionBar } from '@/components/custom/action-bar';
import { CitadelIcons } from '@/lib/icons';
import { useGitReposGroup } from './hooks/useGitReposGroup';
const EMPTY_GIT_REPOS: never[] = [];

export const GitRepoComponents: RequiredComponents = {
  Icon: CitadelIcons.GitRepository,
  Content: ({ items, actions, isLoading }) => (
    <div className="flex flex-col gap-6">
      <GitReposTable items={items} actions={actions} isLoading={isLoading} />
    </div>
  ),
  DropdownActions: GitRepoDropdownActions,
  GroupActions: ({ items }) => (
    <ActionBar type="GitRepository" items={items} actions={Object.values(GitRepoGroupActions)} />
  ),
  header: {
    joined: true,
    title: 'Repositories',
    subtitle: 'Manage Git repositories and sync settings.',
    showSearch: true,
    showAdd: true,
    showTagFilter: true,
    addButtonTitle: 'Add Repository',
  },
  useData(): ResourceDataHookResult<AuthorizedGitRepositoryView> {
    const { gitRepos, capabilities, isLoading, error, refetch, isFetching } = useGitReposGroup();
    return { error, refetch, isFetching, items: gitRepos ?? EMPTY_GIT_REPOS, isLoading, capabilities };
  },
  filterItems: (items, search) => {
    if (!search.trim()) return items;
    const s = search.toLowerCase();
    return items.filter(
      (v) =>
        v.name?.toLowerCase().includes(s) ||
        v.url?.toLowerCase().includes(s) ||
        v.id?.toLowerCase().includes(s) ||
        v.id?.substring(0, 12).toLowerCase().includes(s),
    );
  },
};
