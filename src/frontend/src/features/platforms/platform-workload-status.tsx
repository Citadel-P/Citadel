import { WorkloadStatusCounts } from '@/api/generated/api.types';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { resourceColor } from '@/components/custom/category-colors';
import { statusIndicatorClass } from '@/components/custom/status-tone';

export const PLATFORM_WORKLOAD_ICON_CLASS_NAMES = {
  containers: resourceColor('containers').icon,
  deployments: resourceColor('deployments').icon,
  stacks: resourceColor('stacks').icon,
  images: resourceColor('images').icon,
  volumes: resourceColor('volumes').icon,
  networks: resourceColor('networks').icon,
  backups: resourceColor('backups').icon,
} as const;

export type WorkloadState = {
  label: string;
  value: string | number | null | undefined;
  colorClassName: string;
  showWhenEmpty?: boolean;
};

type ContainerWorkloadStatusCounts = {
  running?: string | number | null;
  stopped?: string | number | null;
  paused?: string | number | null;
};

export const WorkloadStatusBreakdown = ({
  states,
  showSeparator = true,
}: {
  states: WorkloadState[];
  showSeparator?: boolean;
}) => {
  const visibleStates = states.filter((item) => item.showWhenEmpty || Number(item.value ?? 0) > 0);

  if (visibleStates.length === 0) {
    return null;
  }

  return (
    <>
      {showSeparator && <span className="h-3 w-px shrink-0 bg-border" />}
      <div className="flex min-w-0 flex-wrap items-center justify-center gap-x-1.5 gap-y-0.5">
        {visibleStates.map((item) => (
          <Tooltip key={item.label}>
            <TooltipTrigger asChild>
              <span
                aria-label={`${item.label}: ${item.value ?? 0}`}
                className="inline-flex cursor-default items-center gap-1 text-2xs text-muted-foreground">
                <span className={cn('h-1.5 w-1.5 rounded-full', item.colorClassName)} />
                <span className="tabular-nums">{item.value ?? 0}</span>
              </span>
            </TooltipTrigger>
            <TooltipContent>{item.label}</TooltipContent>
          </Tooltip>
        ))}
      </div>
    </>
  );
};

export const getContainerStates = (counts: ContainerWorkloadStatusCounts): WorkloadState[] => [
  state('Running', counts.running, statusIndicatorClass.success),
  state('Stopped', counts.stopped, statusIndicatorClass.neutral),
  state('Paused', counts.paused, statusIndicatorClass.warning),
];

const getAvailabilityStates = (counts?: WorkloadStatusCounts | null): WorkloadState[] => [
  state('Healthy', counts?.healthy, statusIndicatorClass.success),
  state('Degraded', counts?.degraded, statusIndicatorClass.warning),
  state('Failed', counts?.failed, statusIndicatorClass.danger, false),
  state('Stopped', counts?.stopped, statusIndicatorClass.neutral),
  state('In progress', counts?.inProgress, statusIndicatorClass.info, false),
  state('Unknown', counts?.unknown, statusIndicatorClass.unknown, false),
];

export const getDeploymentStates = getAvailabilityStates;
export const getServiceStates = getAvailabilityStates;

export const getStackStates = (counts?: WorkloadStatusCounts | null): WorkloadState[] => [
  state('Healthy', counts?.healthy, statusIndicatorClass.success),
  state('Degraded', counts?.degraded, statusIndicatorClass.warning),
  state('Failed', counts?.failed, statusIndicatorClass.danger, false),
  state('Stopped', counts?.stopped, statusIndicatorClass.neutral),
  state('Paused', counts?.paused, statusIndicatorClass.warning),
  state('In progress', counts?.inProgress, statusIndicatorClass.info, false),
  state('Unknown', counts?.unknown, statusIndicatorClass.unknown, false),
];

const state = (
  label: string,
  value: string | number | null | undefined,
  colorClassName: string,
  showWhenEmpty = true,
): WorkloadState => ({
  label,
  value,
  colorClassName,
  showWhenEmpty,
});
