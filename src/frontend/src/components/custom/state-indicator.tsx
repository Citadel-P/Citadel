import { memo, type ReactNode } from 'react';
import { cn } from '@/lib/utils';

import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip';
import { LoaderCircle } from 'lucide-react';
import { StateBadge, type StateBadgeKind } from './state-badge';
import { statusIconClass, statusIndicatorClass } from './status-tone';
import { resolveStatus, type StateIndicatorKind, type StateValue } from './status-resolver';

export { getSwarmNodeIndicatorValue } from './status-resolver';

/** Use the same status semantics for resource icons and status dots. */
export function getStateIconAppearance(value: StateValue, kind?: StateIndicatorKind) {
  const { tone, tooltip } = resolveStatus(value, false, kind);
  return { className: statusIconClass[tone], label: tooltip };
}

export const StateIndicator = memo(
  ({
    value,
    isProcessing,
    enableLabel,
    kind,
    tooltip,
    className,
    variant = 'dot',
    decorative = false,
  }: {
    value: StateValue;
    isProcessing?: boolean;
    enableLabel?: boolean;
    kind?: StateIndicatorKind;
    tooltip?: ReactNode;
    className?: string;
    variant?: 'dot' | 'badge';
    decorative?: boolean;
  }) => {
    const { tone, tooltip: defaultTooltip } = resolveStatus(value, enableLabel, kind);
    const colorClass = statusIndicatorClass[tone];
    const naming = (label: string) =>
      decorative ? ({ 'aria-hidden': true } as const) : ({ role: 'img', 'aria-label': label } as const);
    if (variant === 'badge') {
      const badgeKind: StateBadgeKind =
        kind === 'container' ||
        kind === 'swarmTask' ||
        kind === 'swarmNode' ||
        kind === 'job' ||
        kind === 'alertSeverity'
          ? kind
          : kind === 'buildRun' || kind === 'scriptRun' || kind === 'backupRun' || kind === 'backupRestore'
            ? 'run'
            : 'default';
      return (
        <StateBadge
          value={value}
          kind={badgeKind}
          label={defaultTooltip}
          title={typeof tooltip === 'string' ? tooltip : undefined}
          tone={tone}
          isProcessing={isProcessing}
          className={className}
          indicator={<span aria-hidden="true" className={cn(colorClass, 'size-2 shrink-0 rounded-full')} />}
        />
      );
    }
    if (isProcessing)
      return <LoaderCircle {...naming('Processing')} className={cn('mr-2 h-3 w-3 animate-spin', className)} />;
    return (
      <TooltipProvider delayDuration={200}>
        <Tooltip>
          <TooltipTrigger asChild>
            <div
              {...naming(typeof tooltip === 'string' ? tooltip : defaultTooltip)}
              className={cn(colorClass, 'mr-3 h-2 w-2 shrink-0 rounded-full', className)}
            />
          </TooltipTrigger>
          <TooltipContent>{tooltip ?? <span>{defaultTooltip}</span>}</TooltipContent>
        </Tooltip>
      </TooltipProvider>
    );
  },
);

StateIndicator.displayName = 'StateIndicator';
