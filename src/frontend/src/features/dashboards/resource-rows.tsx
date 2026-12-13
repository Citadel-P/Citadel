import type { DashboardMetricSource } from '@/api/generated/api.types';
import { useNavigate } from 'react-router';
import { ChartNoAxesCombined, ExternalLink, FileText, Link as LinkIcon } from 'lucide-react';
import { DropdownActions } from '@/components/custom/dropdown-with-dialog';
import { ActivityAlertZone } from '@/components/custom/task-sheet';
import { SwarmServiceFailureAlert } from '@/features/swarm-services/failure-alert';
import { useCopyToClipboard } from '@/hooks/useCopyToClipboard';
import Loader from '@/components/ui/loader';
import { useRead } from '@/lib/hooks';
import { WorkloadHealthSummary } from '@/features/workload-health/card';
import { workloadHealthStatus } from '@/features/workload-health/health';
import { monitoringLink } from '@/lib/monitoring-link';
export function ResourceMenu({
  kind,
  path,
  logs,
  range,
}: {
  kind: DashboardMetricSource['kind'];
  path: string;
  logs?: boolean;
  range?: number;
}) {
  const navigate = useNavigate();
  const [, copy] = useCopyToClipboard();
  return (
    <div className="shrink-0 [@media(hover:hover)]:opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
      <DropdownActions
        items={[
          { id: 'open', label: 'Open', icon: <ExternalLink />, onClick: () => navigate(path) },
          {
            id: 'stats',
            label: 'Statistics',
            icon: <ChartNoAxesCombined />,
            onClick: () => navigate(monitoringLink(path, kind, 'stats', range)),
          },
          ...(logs
            ? [
                {
                  id: 'logs',
                  label: 'Logs',
                  icon: <FileText />,
                  onClick: () => navigate(monitoringLink(path, kind, 'logs')),
                },
              ]
            : []),
          {
            id: 'copy',
            label: 'Copy link',
            icon: <LinkIcon />,
            onClick: () => void copy(new URL(path, window.location.origin).href),
          },
        ]}
      />
    </div>
  );
}
export function WorkloadDetail({ kind, id }: { kind: Exclude<DashboardMetricSource['kind'], 'Platform'>; id: string }) {
  const opts = { staleTime: 15000, retry: false };
  const deployment = useRead('getDeployment', { deploymentId: id }, { ...opts, enabled: kind === 'Deployment' });
  const stack = useRead('getStack', { stackId: id }, { ...opts, enabled: kind === 'Stack' });
  const service = useRead('getManagedSwarmService', { id }, { ...opts, enabled: kind === 'SwarmService' });
  const query = kind === 'Stack' ? stack : kind === 'Deployment' ? deployment : service;
  if (query.isError) return <p role="status">Resource details unavailable.</p>;
  if (!query.data) return <Loader />;
  const resource = query.data.data;
  const activity =
    'latestActivityView' in resource && ['Failed', 'Degraded'].includes(resource.status)
      ? resource.latestActivityView
      : null;
  return (
    <div className="space-y-3 [overflow-wrap:anywhere]">
      {activity && <ActivityAlertZone info={activity.info} activity={activity} date={activity.createdAt} expanded />}
      {'synchronizationState' in resource && <SwarmServiceFailureAlert resource={resource} expanded />}
      <WorkloadHealthSummary resource={resource} unavailable={workloadHealthStatus(resource) === 'Unknown'} />
    </div>
  );
}
