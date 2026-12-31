import { AlertMessage } from '@/components/custom/alert-message';
import { Button } from '@/components/ui/button';
import { hasCapability, isPlatformPaused } from '@/lib/resource-capabilities';
import { resourceTags, resourceActions } from '@/components/custom/resource-form-parts';
import { useSwarmHostUpdateChanges } from './host-updates';
import { PlatformSecurityCount, PlatformSecurityTab } from './platform-security';
import { Activity, Boxes, Shield, ChartNoAxesCombined, SlidersHorizontal } from 'lucide-react';
import { StateIndicator } from '@/components/custom/state-indicator';
import { PlatformType, PlatformView } from '@/api/generated/api.types';
import { StateBadge } from '@/components/custom/state-badge';
import { ActivitiesTab } from '@/features/activities';
import {
  RequiredFormComponents,
  ResourceFormDataHookResult,
  RequiredFormFields,
  ResourceTabElement,
} from '@/pages/types';
import { PlatformInfoActions } from '../actions';
import { usePlatformBackupSummaries } from '../platform-backups';
import { PlatformForm } from './form';
import { useCanManageAvailability } from './hooks/usePlatformForm';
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
import { PlatformSwitcher } from './platform-switcher';

type PlatformFormResource = PlatformView & RequiredFormFields;

const toFormResource = (platform: PlatformView): PlatformFormResource =>
  ({
    ...platform,
    description: platform.description ?? null,
  }) as PlatformFormResource;

function PlatformPauseBanner({ resource }: { resource: PlatformFormResource }) {
  const canManage = useCanManageAvailability('edit', resource) && hasCapability(resource, 'canWrite');
  const manual = resource.status === 'Disabled';
  const section = manual ? 'availability' : 'windows';
  return (
    <AlertMessage
      type="info"
      title={manual ? 'Platform disabled' : 'Maintenance in progress'}
      action={
        canManage && (
          <Button
            type="button"
            variant="link"
            size="sm"
            aria-controls={section}
            onClick={() => {
              const target = document.getElementById(section);
              target?.scrollIntoView({ block: 'start' });
              target?.querySelector<HTMLElement>('button:enabled')?.focus({ preventScroll: true });
            }}>
            {manual ? 'Manage availability' : 'Manage windows'}
          </Button>
        )
      }>
      {resource.availability?.reason && <p className="break-words">{resource.availability.reason}</p>}
      Monitoring and operations are paused. Workloads continue running.
      {resource.nextTransition && <> Next availability check {new Date(resource.nextTransition).toLocaleString()}.</>}
    </AlertMessage>
  );
}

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
            {isPlatformPaused(resource.status) && <PlatformPauseBanner resource={resource} />}
            {resource.type === PlatformType.DockerSwarm && <SwarmConfigSummary resource={resource} />}
            <PlatformForm mode="edit" resource={resource} disabled={!hasCapability(resource, 'canWrite')} />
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
        Content: ({ resource }) => <PlatformSecurityTab platform={resource} />,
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
