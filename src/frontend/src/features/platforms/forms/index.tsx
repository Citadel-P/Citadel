import { resourceTags, resourceActions } from '@/components/custom/resource-form-parts';
import { useSwarmHostUpdateChanges } from './host-updates';
import { PlatformSecurityCount, PlatformSecurityTab } from './platform-security';
import { Activity, Boxes, Shield, ChartNoAxesCombined, SlidersHorizontal } from 'lucide-react';
import { StateIndicator } from '@/components/custom/state-indicator';
import { PlatformType, PlatformView } from '@/api/generated/api.types';
import { StateBadge } from '@/components/custom/state-badge';
import { ActivitiesTab } from '@/features/activities';
import { hasCapability } from '@/lib/resource-capabilities';
import {
  RequiredFormComponents,
  ResourceFormDataHookResult,
  RequiredFormFields,
  ResourceTabElement,
} from '@/pages/types';
import { PlatformInfoActions } from '../actions';
import { usePlatformBackupSummaries } from '../platform-backups';
import { PlatformForm } from './form';
import { usePlatformGroup } from './hooks/usePlatformGroup';
import { PlatformStatsTab } from './platform-stats';
import { PlatformHostSummary } from './platform-host-summary';
import { SwarmPlatformSummary } from '@/features/swarm/platform-summary';
import { SwarmNodeAgentCoveragePanel } from './swarm-node-agent-coverage';
import { DockerIcon } from '@/lib/icons';
import { useParams } from 'react-router';
import {
  inventorySegment,
  platformInventory,
  platformInventoryGroup,
  platformInventoryPath,
  type PlatformInventoryGroup,
} from '../platform-inventory';
import { PlatformInventory } from './platform-inventory';
import { PlatformHostDirectories } from '../host-compose-directories';
import { PlatformSwitcher } from './platform-switcher';

type PlatformFormResource = PlatformView & RequiredFormFields;

const toFormResource = (platform: PlatformView): PlatformFormResource =>
  ({
    ...platform,
    description: platform.description ?? null,
  }) as PlatformFormResource;

const SwarmConfigSummary = ({ resource }: { resource: PlatformFormResource }) => {
  const { summaries, isLoading, isError } = usePlatformBackupSummaries([resource.id]);

  return (
    <div className="flex flex-col gap-2">
      <SwarmPlatformSummary
        platformId={resource.id}
        networkCount={resource.networkCount}
        serviceStatusCounts={resource.swarmServiceStatusCounts}
        backupSummary={summaries.get(resource.id)}
        isBackupSummaryLoading={isLoading}
        isBackupSummaryError={isError}
      />
      <SwarmNodeAgentCoveragePanel platformId={resource.id} platformName={resource.name} />
    </div>
  );
};

function inventoryTab(
  label: string,
  Icon: ResourceTabElement<PlatformFormResource>['Icon'],
  group: PlatformInventoryGroup,
): ResourceTabElement<PlatformFormResource> {
  return {
    label,
    Icon,
    hidden: (platform) => group === 'swarm' && platform.type !== PlatformType.DockerSwarm,
    route: {
      href: (platform) => platformInventoryPath(platform.id, inventorySegment(platformInventory[group][0])),
      matches: (pathname, platform) => {
        const prefix = platformInventoryPath(platform.id, '');
        return (
          pathname.startsWith(prefix) &&
          platformInventoryGroup(pathname.slice(prefix.length).replace(/\/$/, '')) === group
        );
      },
    },
    Content: ({ resource }) => <PlatformInventory platformId={resource.id} group={group} />,
  };
}

export const PlatformFormComponents: RequiredFormComponents<PlatformFormResource> = {
  AddForm: {
    Content: () => <PlatformForm mode="add" />,
  },
  EditForm: {
    Header: {
      Indicator: ({ resource }) => (
        <>
          <StateBadge
            indicator={<StateIndicator value={resource.status} className="mr-0" kind="platform" />}
            value={resource.status}
          />
          <PlatformSwitcher platformId={resource.id} />
        </>
      ),
      ActionButtons: resourceActions({ delete: PlatformInfoActions.delete }),
      Tags: resourceTags('Platform'),
      Footer: ({ resource }) => <PlatformHostSummary platform={resource} />,
    },
    Tabs: [
      {
        label: 'Config',
        Icon: SlidersHorizontal,
        route: { href: (platform) => `/platforms/edit/${platform.id}#config` },
        Content: ({ resource }) => (
          <div className="flex min-w-0 flex-col gap-(--section-gap)">
            {resource.type === PlatformType.DockerSwarm && <SwarmConfigSummary resource={resource} />}
            <PlatformForm mode="edit" resource={resource} disabled={!hasCapability(resource, 'canWrite')} />
            {resource.type === PlatformType.Docker && <PlatformHostDirectories platform={resource} />}
          </div>
        ),
      },
      inventoryTab('Docker Resources', DockerIcon, 'docker'),
      inventoryTab('Swarm', Boxes, 'swarm'),
      {
        label: 'Stats',
        Icon: ChartNoAxesCombined,
        route: { href: (platform) => `/platforms/edit/${platform.id}#stats` },
        Content: ({ resource }) => <PlatformStatsTab platform={resource} />,
      },
      {
        label: 'Security',
        Icon: Shield,
        route: { href: (platform) => `/platforms/edit/${platform.id}#security` },
        Count: PlatformSecurityCount,
        Content: ({ resource }) => (
          <PlatformSecurityTab platform={resource} canCheck={hasCapability(resource, 'canWrite')} />
        ),
      },
      {
        label: 'Activity',
        Icon: Activity,
        route: { href: (platform) => `/platforms/edit/${platform.id}#activity` },
        Content: ({ resource }) => <ActivitiesTab resourceId={resource.id} resourceType="Platform" />,
      },
    ],
    useData: function (id: string): ResourceFormDataHookResult {
      const { platformId } = useParams();
      const { platform, isLoading, error, refetch, isFetching } = usePlatformGroup(id, !platformId);
      useSwarmHostUpdateChanges(platform?.type === PlatformType.DockerSwarm ? platform.id : undefined);
      return { error, refetch, isFetching, item: platform ? toFormResource(platform) : undefined, isLoading };
    },
  },
};
