import { filterByText } from '@/lib/resource-search';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { GitReposTable } from './table';
import { AuthorizedGitRepositoryView } from '@/api/generated/api.types';
import { GitRepoDropdownActions, GitRepoGroupActions } from './actions';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { CitadelIcons } from '@/lib/icons';
import { useGitReposGroup } from './hooks/useGitReposGroup';
const EMPTY_GIT_REPOS: never[] = [];

export const GitRepoComponents: RequiredComponents = {
  Icon: CitadelIcons.GitRepository,
  Content: GitReposTable,
  DropdownActions: GitRepoDropdownActions,
  GroupActions: resourceGroupActions('GitRepository', GitRepoGroupActions),
  header: {
    subtitle: 'Manage Git repositories and sync settings.',
    showTagFilter: true,
  },
  useData(): ResourceDataHookResult<AuthorizedGitRepositoryView> {
    const { gitRepos, capabilities, isLoading, error, refetch, isFetching } = useGitReposGroup();
    return { error, refetch, isFetching, items: gitRepos ?? EMPTY_GIT_REPOS, isLoading, capabilities };
  },
  filterItems: (items, search) => filterByText(items, search, (item) => [item.name, item.url, item.id]),
};
