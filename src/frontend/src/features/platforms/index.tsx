import { filterByNameAndId } from '@/lib/resource-search';
import { type PlatformView } from '@/api/generated/api.types';
import { RegularResourceComponents } from '@/pages/types';
import { Platforms } from './platforms';
import { PlatformDropdownActions } from './actions';
import { PlatformOrderProvider, PlatformPinAction, PlatformSortButton, useOrderedPlatforms } from './platform-order';
import { CitadelIcons } from '@/lib/icons';

export const PlatformComponents: RegularResourceComponents<PlatformView> = {
  Provider: PlatformOrderProvider,
  Icon: CitadelIcons.Platform,
  header: {
    joined: false,
    subtitle: 'Connect platforms for real-time monitoring, alerts, and container workloads.',
    showTagFilter: true,
    Extra: PlatformSortButton,
    addButtonUrl: '/platforms/add',
  },

  Content: ({ items, actions, isLoading, realtimeGroup }) => {
    return <Platforms groupName={realtimeGroup} items={items} actions={actions} isLoading={isLoading} />;
  },
  DropdownActions: { pin: PlatformPinAction, ...PlatformDropdownActions },
  useData: useOrderedPlatforms,
  filterItems: filterByNameAndId,
};
