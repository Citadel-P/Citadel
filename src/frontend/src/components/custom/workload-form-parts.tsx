import { useContext, type ComponentProps, type ComponentType } from 'react';
import { Waypoints } from 'lucide-react';
import {
  ResourceControlState,
  type DeploymentView,
  type StackView,
  type ManagedSwarmServiceView,
} from '@/api/generated/api.types';
import { WorkloadNetworkAction } from '@/features/docker-resources/networks/workload-network-action';
import { WorkloadHealthCard } from '@/features/workload-health/card';
import type { HealthResourceKind } from '@/features/workload-health/table';
import { ResourceBackupIndicator } from '@/features/backup-policies/resource-backup-indicator';
import { WorkloadProtectionsIndicator } from '@/features/platforms/forms/platform-security';
import { hasCapability } from '@/lib/resource-capabilities';
import type { ResourceTabElement } from '@/pages/types';
import { ResourceBindingsTab } from './resource-bindings-tab';
import { configTab } from './resource-form-parts';
import { CompactHeader } from '@/lib/context/compact-header';
import { WorkloadPlatform } from './workload-summary';
import { StateBadge } from './state-badge';
import { StateIndicator } from './state-indicator';

export type Workload = DeploymentView | StackView | ManagedSwarmServiceView;

export function WorkloadStatus({ resource }: { resource: Workload }) {
  const compact = useContext(CompactHeader);
  const value = 'health' in resource ? resource.health : resource.status;
  return (
    <>
      <StateBadge
        indicator={<StateIndicator value={value} className="mr-0" />}
        value={value}
        isProcessing={resource.controlState === ResourceControlState.Processing}
      />
      {compact && (resource.platformId || resource.platformName) && (
        <div className="ml-2 max-w-20 border-l pl-2 sm:max-w-44 text-xs text-muted-foreground">
          <WorkloadPlatform resource={resource} />
        </div>
      )}
    </>
  );
}

export function WorkloadDiagnostics({ resource, kind }: { resource: Workload; kind: HealthResourceKind }) {
  const { id, platformId, backupCoverage } = resource;
  const source = {
    Deployment: { $type: 'Deployment', deploymentId: id },
    Stack: { $type: 'Stack', stackId: id },
    SwarmService: { $type: 'SwarmService', swarmServiceId: id },
  } as const;
  return (
    <div
      role="group"
      aria-label={`${kind === 'SwarmService' ? 'Swarm Service' : kind} diagnostics`}
      className={kind === 'Deployment' ? 'flex items-center gap-1.5' : 'flex items-center gap-3'}>
      <WorkloadNetworkAction resource={resource} kind={kind} />
      <WorkloadHealthCard resource={resource} kind={kind} triggerVariant="icon" />
      <ResourceBackupIndicator source={source[kind]} coverage={backupCoverage} />
      <WorkloadProtectionsIndicator platformId={platformId} kind={kind} resourceId={id} />
    </div>
  );
}

export function workloadConfigTab(
  Form: ComponentType<{
    mode: 'edit';
    disabled: boolean;
    metadataChanged?: boolean;
    bindingNotice?: boolean;
    canViewResourceBindings?: boolean;
  }>,
) {
  return configTab<DeploymentView | StackView>(({ resource, ...props }) => (
    <Form
      {...props}
      bindingNotice={!!resource.bindingStatus || !!resource.needsSopsCredential}
      canViewResourceBindings={resource.capabilities?.canViewResourceBindings}
    />
  ));
}

export function bindingsTab<T extends { id: string } = { id: string }>(
  scope: ComponentProps<typeof ResourceBindingsTab>['scope'],
  Content?: ResourceTabElement<T>['Content'],
): ResourceTabElement<T> {
  return {
    label: 'Bindings',
    Icon: Waypoints,
    disabled: (resource) => !hasCapability(resource, 'canViewResourceBindings'),
    Content:
      Content ??
      (({ resource }) => (
        <ResourceBindingsTab scope={scope} resourceId={resource.id} disabled={!hasCapability(resource, 'canWrite')} />
      )),
  };
}
