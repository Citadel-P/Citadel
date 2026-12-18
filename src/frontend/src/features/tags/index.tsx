import { filterByText } from '@/lib/resource-search';
import { TagView } from '@/api/generated/api.types';
import { ActionBar } from '@/components/custom/action-bar';
import { CitadelIcons } from '@/lib/icons';
import { useRead } from '@/lib/hooks';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { TagDropdownActions, TagGroupActions } from './actions';
import { TagCreateDialog } from './dialogs';
import { TagsTable } from './table';

const EMPTY_TAGS: never[] = [];

export const TagComponents: RequiredComponents<TagView> = {
  Icon: CitadelIcons.Tag,
  Content: ({ items, actions, isLoading }) => <TagsTable items={items} actions={actions} isLoading={isLoading} />,
  header: {
    joined: true,
    subtitle: 'Create and maintain global tags used to organize resources.',
    showSearch: true,
    showAdd: true,
    AddDialog: TagCreateDialog,
  },
  DropdownActions: TagDropdownActions,
  GroupActions: ({ items }) => {
    return <ActionBar type="Tag" items={items} actions={Object.values(TagGroupActions)} />;
  },
  useData(): ResourceDataHookResult<TagView> {
    const { data, isLoading, error, refetch, isFetching } = useRead('listTags');
    return {
      error,
      refetch,
      isFetching,
      items: data?.data.tags ?? EMPTY_TAGS,
      isLoading,
      capabilities: data?.data.capabilities,
    };
  },
  filterItems: (items, search) => filterByText(items, search, (item) => [item.name, item.normalizedName, item.id]),
};
