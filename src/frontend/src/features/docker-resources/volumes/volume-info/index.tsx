import { useCallback, useEffect, useMemo, useRef } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { resourceQueryKey } from '@/api/dispatch';
import { useVolumeUpdates, type VolumeUpdate } from '../hooks/useVolumesGroup';
import { AlertMessage } from '@/components/custom/alert-message';
import { StateIndicator } from '@/components/custom/state-indicator';
import { SystemBadge } from '@/components/custom/system-badge';
import { Box, HardDrive } from 'lucide-react';
import { DetailSection, DetailMetadata } from '@/components/custom/resource-detail';
import { VolumeView } from '@/api/generated/api.types';
import { ContainerInfoTable } from './container-info-table';
import { useRead } from '@/lib/hooks';
import { StateBadge } from '@/components/custom/state-badge';
import { RequiredDockerInfoComponents } from '@/pages/types';
import { GenericActionBarButtons } from '@/components/custom/action-bar';
import { VolumeOverview } from './volume-overview';
import { VolumeInfoActions } from './actions';
import { volumeUsage } from '../volume-usage';
import { hasCapability } from '@/lib/resource-capabilities';
import { useSearchParams } from 'react-router';

export const VolumeInfoComponents: RequiredDockerInfoComponents<VolumeView> = {
  Header: {
    Icon: HardDrive,
    Status: ({ resource }) => {
      const usage = volumeUsage(resource);
      return (
        <StateBadge
          indicator={<StateIndicator value={usage} className="mr-0" />}
          value={usage}
          label={usage === 'unknown' ? 'Unknown' : usage ? 'In use' : 'Unused'}
        />
      );
    },
    NameSuffix: ({ resource }) => (resource.isSystem ? <SystemBadge description="Citadel system volume" /> : null),
    ActionButtons: ({ resource }) => {
      return <GenericActionBarButtons resource={resource} actions={Object.values(VolumeInfoActions)} />;
    },
  },

  SubHeader: ({ resource }) => (hasCapability(resource, 'canRead') ? <VolumeOverview volume={resource} /> : null),
  Footer: ({ resource }) => (hasCapability(resource, 'canRead') ? <VolumeDetails resource={resource} /> : null),
  useData: function useVolumeInspection(platformId: string, resourceId: string) {
    const [searchParams] = useSearchParams();
    const dockerNodeId = searchParams.get('dockerNodeId') ?? undefined;
    const client = useQueryClient();
    const args = useMemo(
      () => ({ platformId, name: resourceId, query: { dockerNodeId } }),
      [platformId, resourceId, dockerNodeId],
    );
    const { data, isLoading, error, refetch, isFetching } = useRead('inspectVolume', args);
    // Volume snapshots omit attached containers. Only reinspect the open volume
    // when the snapshot covers its daemon and name.
    const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
    const onUpdate = useCallback(
      (update: VolumeUpdate) => {
        if (update.platformId !== platformId || timer.current) return;
        if (update.scope === 'one' && (dockerNodeId || update.id !== resourceId)) return;
        if (update.scope === 'manager' && dockerNodeId) return;
        if (update.scope === 'nodes' && !dockerNodeId) return;
        const refresh = setTimeout(async () => {
          const filter = { queryKey: resourceQueryKey('inspectVolume', args), exact: true, type: 'active' as const };
          // A pending inspection may predate the event. Share it, then read once
          // more if this volume is still open, even on a cold cache.
          if (client.isFetching(filter)) await client.refetchQueries(filter, { cancelRefetch: false });
          if (timer.current !== refresh) return;
          timer.current = undefined;
          await client.invalidateQueries(filter, { cancelRefetch: false });
        }, 250);
        timer.current = refresh;
      },
      [platformId, dockerNodeId, resourceId, client, args],
    );
    useEffect(
      () => () => {
        clearTimeout(timer.current);
        timer.current = undefined;
      },
      [onUpdate],
    );
    useVolumeUpdates(platformId, onUpdate);
    const resource = error && data ? { ...data.data, isStale: true } : data?.data;
    return { refetch, isFetching, resource, isLoading, error };
  },
};

const VolumeDetails = ({ resource }: { resource: VolumeView }) => {
  return (
    <div className="flex flex-col gap-(--section-gap)">
      {resource.contentAccessAllowed !== true && (
        <AlertMessage type="info" title="File access unavailable">
          {resource.contentAccessAllowed === false
            ? 'Browsing and downloads are disabled for Citadel system storage and volumes with custom storage drivers or options, including for administrators.'
            : 'Storage protection could not be verified. Refresh this volume and check that Docker reports the system container mounts and volume mount point.'}
        </AlertMessage>
      )}
      <DetailSection title={`Attached containers (${resource.containers?.length ?? 0})`} icon={Box}>
        {resource.containers?.length ? (
          <ContainerInfoTable volume={resource} />
        ) : (
          <p className="text-sm text-muted-foreground">
            {volumeUsage(resource) !== false
              ? 'Attachment details are unavailable.'
              : 'No containers currently reference this volume.'}
          </p>
        )}
      </DetailSection>
      <DetailMetadata title="Driver options" items={resource.options} />
      <DetailMetadata items={resource.labels} />
    </div>
  );
};
