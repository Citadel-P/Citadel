import { useMemo } from 'react';
import { AlertEventStatus, AlertEventView, type AlertResourceType } from '@/api/generated/api.types';
import { useRead } from '@/lib/hooks';
import { useAlertEventQuery, type AlertEventQueryState } from '@/lib/atoms';
import { useAlertFeed } from '@/lib/context/app-context';
import { latestAlertEvent, newestAlertFirst } from '@/lib/alert-events';

export const useAlertEventsList = (resourceId?: string, resourceType?: AlertResourceType, pageSize?: number) => {
  const [query] = useAlertEventQuery();
  const filters = useMemo(
    () => ({
      ...query,
      resourceId: resourceId ?? query.resourceId,
      resourceType: resourceType ?? query.resourceType,
      pageSize: pageSize ?? query.pageSize,
    }),
    [query, resourceId, resourceType, pageSize],
  );
  return useAlertPage(filters);
};

export const useAlertPage = (
  query: AlertEventQueryState,
  options?: { enabled: boolean; staleTime: number; refetchInterval?: number | false },
  tags?: string[],
) => {
  const { liveAlertEvents, receivedAlertEventIds, alertFeedConnected } = useAlertFeed();

  const { data, isLoading, error, refetch, isFetching } = useRead(
    'listAlertEvents',
    {
      query: {
        tags,
        Page: query.page,
        PageSize: query.pageSize,
        ResourceType: query.resourceType === 'All' ? undefined : query.resourceType,
        AlertType: query.alertType === 'All' ? undefined : query.alertType,
        ResourceId: query.resourceId,
        UnresolvedOnly: query.unresolvedOnly,
      },
    },
    options,
  );

  const serverPagedAlertEvents = data?.data?.pagedResult;

  const pagedAlertEvents = useMemo(() => {
    // Global notifications do not establish membership in a tagged page.
    if (tags?.length || alertFeedConnected === false) return serverPagedAlertEvents;
    if (!serverPagedAlertEvents) return undefined;

    const pageSizeValue = Number(serverPagedAlertEvents.pageSize ?? 0) || serverPagedAlertEvents.items.length || 1;

    const matchesFilters = (alertEvent: AlertEventView) => {
      const targetResourceType = query.resourceType;
      const targetResourceId = query.resourceId;

      if (targetResourceType !== 'All' && alertEvent.resourceType !== targetResourceType) return false;
      if (query.alertType !== 'All' && alertEvent.type !== query.alertType) return false;
      if (targetResourceId && alertEvent.resourceId !== targetResourceId) return false;
      if (query.unresolvedOnly && alertEvent.status === AlertEventStatus.Resolved) return false;

      return true;
    };

    const pageById = new Map(
      serverPagedAlertEvents.items.map((event) => [event.id, latestAlertEvent(event, liveAlertEvents[event.id])]),
    );
    // Merge new rows only on page one. Once a full server page has advanced
    // past a notification, that row already counts toward its total.
    const boundary = serverPagedAlertEvents.items[pageSizeValue - 1];
    const receivedItems = (query.page === 1 ? receivedAlertEventIds : [])
      .filter((id) => !pageById.has(id))
      .map((id) => liveAlertEvents[id])
      .filter((event): event is AlertEventView => !!event && matchesFilters(event))
      .filter((event) => !boundary || newestAlertFirst(event, boundary) < 0);
    const baseItems = [...pageById.values()].filter(matchesFilters);
    const removedVisibleItems = pageById.size - baseItems.length;
    const items = receivedItems.length ? [...receivedItems, ...baseItems].sort(newestAlertFirst) : baseItems;

    return {
      ...serverPagedAlertEvents,
      items: items.slice(0, pageSizeValue),
      totalCount: Math.max(
        0,
        Number(serverPagedAlertEvents.totalCount ?? 0) - removedVisibleItems + receivedItems.length,
      ),
    };
  }, [serverPagedAlertEvents, receivedAlertEventIds, liveAlertEvents, query, tags, alertFeedConnected]);

  return { error, refetch, isFetching, pagedAlertEvents, isLoading };
};
