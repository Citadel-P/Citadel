import { useRealtimeContext } from '@/lib/context/realtime-context';
import { Button } from '@/components/ui/button';
import { useState } from 'react';
import { ResourceCardsSkeleton } from '@/pages/resource-skeleton';
import { EmptyState, usePageEmptyState } from '@/components/ui/empty-state';
import { AlertMessage } from '@/components/custom/alert-message';
import { PlatformType, PlatformView } from '@/api/generated/api.types';
import { DockerPlatform } from './docker-platform';
import { ActionData } from '@/pages/types';

export const Platforms = ({
  items,
  actions,
  isLoading,
  groupName = 'platforms',
}: {
  items: PlatformView[];
  isLoading: boolean;
  groupName?: string;
  actions: Record<
    string,
    React.FC<{ resource: PlatformView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >;
}) => {
  const pageEmptyState = usePageEmptyState();
  const { groups } = useRealtimeContext();
  const [retrying, setRetrying] = useState(false);
  const retry = async () => {
    if (!groups) return;
    setRetrying(true);
    try {
      await groups.retryGroup(groupName);
    } finally {
      setRetrying(false);
    }
  };

  return (
    <>
      {groups?.capacityGroups.has(groupName) && (
        <AlertMessage
          type="warning"
          action={
            <Button variant="outline" size="sm" disabled={retrying} onClick={() => void retry().catch(console.warn)}>
              {retrying ? 'Retrying…' : 'Retry live updates'}
            </Button>
          }>
          Live updates paused because the platform list exceeds the snapshot limit. Displayed platforms may be out of
          date.
        </AlertMessage>
      )}
      {isLoading && !items?.length && <ResourceCardsSkeleton />}
      {(!items || !items.length) && !isLoading && (
        <EmptyState className="rounded-lg border bg-card" {...(pageEmptyState ?? { title: 'No platforms yet' })} />
      )}
      {(items ?? []).map(
        (platform) =>
          (platform.type === PlatformType.Docker || platform.type === PlatformType.DockerSwarm) && (
            <div key={`${platform.id}`} className="space-y-1 rounded-sm shadow-2xs">
              <DockerPlatform platform={platform} actions={actions} />
            </div>
          ),
      )}
    </>
  );
};
