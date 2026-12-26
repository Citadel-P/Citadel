import { hasQueryTagFilter, reconcileEventPages } from '@/lib/collection-scope';
import { useCallback, useMemo, useState } from 'react';
import { AlertEventStatus, AlertEventView, Count, type ServerAlertsHttpEvents } from '@/api/generated/api.types';
import { useRead } from '@/lib/hooks';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { RealtimeConnection } from '@/lib/realtime-connection';
import { useQueryClient } from '@tanstack/react-query';
import { latestAlertEvent } from '@/lib/alert-events';
import { canShowCachedResource } from '@/lib/request-error';

export function useAlertEventsGroup() {
  const queryClient = useQueryClient();
  const { data: unresolvedEventsData } = useRead('listAlertEvents', {
    query: { UnresolvedOnly: true, Page: 1, PageSize: 5 },
  });

  const [liveUnresolvedAlertCount, setLiveUnresolvedAlertCount] = useState<number | null>(null);
  // The server sends its latest 100 events. Five older unresolved events can
  // additionally come from the notification query; paginated history stays in React Query.
  const [recent, setRecent] = useState<{ items: AlertEventView[] | null; received: string[] }>({
    items: null,
    received: [],
  });

  const unresolvedAlertCount = useMemo(() => {
    if (liveUnresolvedAlertCount !== null) return liveUnresolvedAlertCount;

    const initialCount = Number(unresolvedEventsData?.data?.pagedResult.totalCount ?? 0);
    return Number.isNaN(initialCount) ? 0 : initialCount;
  }, [unresolvedEventsData, liveUnresolvedAlertCount]);

  const alertEvents = useMemo(() => {
    const seededEvents = unresolvedEventsData?.data?.pagedResult.items ?? [];
    const next: Record<string, AlertEventView> = {};

    if (recent.items?.length === 0) return next;
    const unresolved = recent.items?.filter((item) => item.status !== AlertEventStatus.Resolved).length ?? 0;
    if (liveUnresolvedAlertCount === null || unresolved < liveUnresolvedAlertCount) {
      for (const alertEvent of seededEvents.slice(0, 5)) next[alertEvent.id] = alertEvent;
    }

    for (const item of recent.items ?? []) {
      const seed = seededEvents.find((row) => row.id === item.id);
      next[item.id] = seed ? latestAlertEvent(seed, item) : item;
    }
    return next;
  }, [unresolvedEventsData, recent.items, liveUnresolvedAlertCount]);

  const handleAlertEventReceived = useCallback((alertEvent: AlertEventView) => {
    setRecent((prev) => {
      const existing = prev.items?.find((item) => item.id === alertEvent.id);
      const event = existing ? latestAlertEvent(existing, alertEvent) : alertEvent;
      const items = [event, ...(prev.items ?? []).filter((item) => item.id !== alertEvent.id)].slice(0, 100);
      const ids = new Set(items.map((item) => item.id));
      return { items, received: [alertEvent.id, ...prev.received.filter((id) => id !== alertEvent.id && ids.has(id))] };
    });
  }, []);

  const handleAlertEventsUpdated = useCallback(
    (alertEvents: AlertEventView[], ownerRemoved = false) => {
      const items = alertEvents.slice(0, 100);
      const ids = new Set(items.map((event) => event.id));
      setRecent((prev) => {
        const previous = new Map(prev.items?.map((row) => [row.id, row]));
        return {
          items: items.map((item) => latestAlertEvent(previous.get(item.id) ?? item, item)),
          received: ownerRemoved ? [] : prev.received.filter((id) => ids.has(id)),
        };
      });
      if (ownerRemoved) {
        // The affected history may be older than the live window. Drop stale
        // pages and pending reads before fetching the active scopes again.
        void queryClient.resetQueries({ queryKey: ['listAlertEvents'] });
        void queryClient.resetQueries({
          queryKey: ['getAlertEvent'],
          predicate: ({ queryKey }) => !ids.has((queryKey[1] as { id: string }).id),
        });
        return;
      }
      const byId = new Map(items.map((event) => [event.id, event]));
      // Pages (including the notification seed) outlive the bounded live window.
      // Replace only existing rows so pagination and filter membership stay intact.
      for (const list of queryClient.getQueryCache().findAll({ queryKey: ['listAlertEvents'] })) {
        if (hasQueryTagFilter(list.queryKey)) continue;
        const cached = queryClient.getQueryData<{ data: ServerAlertsHttpEvents }>(list.queryKey);
        const page = cached?.data?.pagedResult;
        if (!cached || !page?.items.some((row) => byId.has(row.id))) continue;
        // A rejoin can change the authorized page even if some rows overlap.
        // Let that read finish. The live overlay supplies newer statuses.
        if (list.state.fetchStatus === 'fetching' || !canShowCachedResource(list.state.error)) continue;
        queryClient.setQueryData(list.queryKey, {
          ...cached,
          data: {
            ...cached.data,
            pagedResult: { ...page, items: page.items.map((row) => latestAlertEvent(row, byId.get(row.id))) },
          },
        });
      }
      const details = queryClient.getQueryCache().findAll({ queryKey: ['getAlertEvent'], type: 'active' });
      for (const detail of details) {
        const id = (detail.queryKey[1] as { id: string }).id;
        const event = byId.get(id);
        if (event) {
          if (!canShowCachedResource(detail.state.error)) continue;
          queryClient.setQueryData<{ data: AlertEventView }>(
            detail.queryKey,
            (cached) => cached && { ...cached, data: latestAlertEvent(cached.data, event) },
          );
        } else {
          // An older open detail can change outside the latest-event window.
          void queryClient.invalidateQueries({ queryKey: detail.queryKey, exact: true });
        }
      }

      // Only the server knows which rows move across a page boundary. Refresh
      // open history even when the new snapshot contains no resolutions.
      const resolved = items.some((event) => event.status === AlertEventStatus.Resolved);
      void reconcileEventPages(queryClient, 'listAlertEvents', (key) => {
        const page = (key[1] as { query?: { Page?: number } } | undefined)?.query?.Page;
        return resolved || hasQueryTagFilter(key) || (page ?? 1) > 1;
      });
    },
    [queryClient],
  );

  const handleUnresolvedAlertCount = useCallback((unresolvedCounts: Count) => {
    setLiveUnresolvedAlertCount(Number(unresolvedCounts.count ?? 0));
  }, []);

  const setupEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.on('AlertEventReceived', handleAlertEventReceived);
      hubConnection.on('AlertEventsUpdated', handleAlertEventsUpdated);
      hubConnection.on('UnresolvedAlertCount', handleUnresolvedAlertCount);
    },
    [handleAlertEventReceived, handleAlertEventsUpdated, handleUnresolvedAlertCount],
  );

  const removeEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.off('AlertEventReceived', handleAlertEventReceived);
      hubConnection.off('AlertEventsUpdated', handleAlertEventsUpdated);
      hubConnection.off('UnresolvedAlertCount', handleUnresolvedAlertCount);
    },
    [handleAlertEventReceived, handleAlertEventsUpdated, handleUnresolvedAlertCount],
  );

  const { isConnected } = useRealtimeGroup({
    groupName: 'alert-events',
    setupEventListeners,
    removeEventListeners,
  });

  return useMemo(
    () => ({
      alertFeedConnected: isConnected,
      unresolvedAlertCount: isConnected
        ? unresolvedAlertCount
        : Number(unresolvedEventsData?.data.pagedResult.totalCount ?? 0),
      liveAlertEvents: alertEvents,
      receivedAlertEventIds: recent.received,
    }),
    [isConnected, unresolvedAlertCount, unresolvedEventsData, alertEvents, recent.received],
  );
}
