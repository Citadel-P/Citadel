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
import { hasCapability } from '@/lib/resource-capabilities';
import { useSearchParams } from 'react-router';

export const VolumeInfoComponents: RequiredDockerInfoComponents<VolumeView> = {
  Header: {
    Icon: HardDrive,
    Status: ({ resource }) => (
      <StateBadge
        indicator={<StateIndicator value={resource.inUse} className="mr-0" />}
        value={resource.inUse}
        label={resource.inUse ? 'In use' : 'Unused'}
      />
    ),
    NameSuffix: ({ resource }) => (resource.isSystem ? <SystemBadge description="Citadel system volume" /> : null),
    ActionButtons: ({ resource }) => {
      return <GenericActionBarButtons resource={resource} actions={Object.values(VolumeInfoActions)} />;
    },
  },

  SubHeader: ({ resource }) => (hasCapability(resource, 'canRead') ? <VolumeOverview volume={resource} /> : null),
  Footer: ({ resource }) => (hasCapability(resource, 'canRead') ? <VolumeDetails resource={resource} /> : null),
  useData: (platformId: string, resourceId: string) => {
    const [searchParams] = useSearchParams();
    const dockerNodeId = searchParams.get('dockerNodeId') ?? undefined;
    const { data, isLoading, error, refetch, isFetching } = useRead(`inspectVolume`, {
      platformId,
      name: resourceId,
      query: { dockerNodeId },
    });
    return { refetch, isFetching, resource: data?.data, isLoading, error };
  },
};

const VolumeDetails = ({ resource }: { resource: VolumeView }) => {
  return (
    <div className="flex flex-col gap-(--section-gap)">
      {resource.contentAccessAllowed !== true && (
        <AlertMessage type="info" title="File access unavailable">
          {resource.contentAccessAllowed === false
            ? 'Browsing and downloads are disabled for Citadel system storage and volumes with custom storage drivers or options, including for administrators.'
            : 'Storage protection has not been verified. Refresh this volume; if this persists on a remote platform, update the owning Agent.'}
        </AlertMessage>
      )}
      <DetailSection title={`Attached containers (${resource.containers?.length ?? 0})`} icon={Box}>
        {resource.containers?.length ? (
          <ContainerInfoTable volume={resource} />
        ) : (
          <p className="text-sm text-muted-foreground">No containers currently reference this volume.</p>
        )}
      </DetailSection>
      <DetailMetadata title="Driver options" items={resource.options} />
      <DetailMetadata items={resource.labels} />
    </div>
  );
};
