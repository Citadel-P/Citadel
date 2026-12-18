import { filterByText } from '@/lib/resource-search';
import { AuthorizedProject } from '@/api/generated/api.types';
import { ActionBar } from '@/components/custom/action-bar';
import { CitadelIcons } from '@/lib/icons';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { BuildDropdownActions, BuildGroupActions } from './actions';
import { useBuildsGroup } from './hooks/useBuildsGroup';
import { BuildsTable } from './table';

const EMPTY_BUILDS: never[] = [];

export const BuildComponents: RequiredComponents<AuthorizedProject> = {
  Icon: CitadelIcons.Build,
  Content: ({ items, actions, isLoading }) => <BuildsTable items={items} actions={actions} isLoading={isLoading} />,
  header: {
    joined: true,
    title: 'Build Projects',
    subtitle: 'Build Docker images from Git repositories and push them to registries.',
    showSearch: true,
    showAdd: true,
    showTagFilter: true,
    addButtonTitle: 'Add Build',
  },
  DropdownActions: BuildDropdownActions,
  GroupActions: ({ items }) => <ActionBar type="Build" items={items} actions={Object.values(BuildGroupActions)} />,
  useData(): ResourceDataHookResult<AuthorizedProject> {
    const { projects, isLoading, capabilities, error, refetch, isFetching } = useBuildsGroup();
    return { error, refetch, isFetching, items: projects ?? EMPTY_BUILDS, isLoading, capabilities };
  },
  filterItems: (items, search) =>
    filterByText(items, search, (item) => [
      item.name,
      item.description,
      item.branch,
      item.imageRepository,
      item.tagTemplates.join(','),
    ]),
};
