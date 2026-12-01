import { Badge } from '@/components/ui/badge';
import { capitalize, cn } from '@/lib/utils';
import { ReactNode } from 'react';
import { LoaderCircle } from 'lucide-react';
import { statusBadgeClass, type StatusTone } from './status-tone';
import { normalizeStatusValue, resolveBadgeTone, type StateBadgeKind, type StateBadgeValue } from './status-resolver';

export { isFailedRunStatus, type StateBadgeKind } from './status-resolver';

export const StateBadge = ({
  value,
  kind = 'default',
  label,
  className,
  isProcessing,
  title,
  indicator,
  tone,
}: StateBadgeProps) => {
  const displayValue = value === null || value === undefined || value === '' ? 'Unknown' : String(value);
  const displayLabel =
    kind === 'activity' && normalizeStatusValue(value) === 'information'
      ? 'Info'
      : kind === 'swarmTask'
        ? capitalize(displayValue)
        : displayValue;
  const content = isProcessing ? 'Processing' : (label ?? displayLabel.replace(/([a-z])([A-Z])/g, '$1 $2'));
  return (
    <Badge
      variant="outline"
      title={title}
      className={cn(
        'min-h-6 gap-1.5 leading-4',
        statusBadgeClass[isProcessing ? 'info' : (tone ?? resolveBadgeTone(value, kind))],
        kind === 'health' && 'min-h-5 gap-1 border-transparent bg-transparent px-1.5 py-0 font-normal',
        className,
      )}>
      {isProcessing ? <LoaderCircle aria-hidden="true" className="animate-spin" /> : indicator}
      {kind === 'health' ? <span className="text-foreground">{content}</span> : content}
    </Badge>
  );
};

type StateBadgeProps = {
  value: StateBadgeValue;
  kind?: StateBadgeKind;
  label?: ReactNode;
  className?: string;
  isProcessing?: boolean;
  title?: string;
  indicator?: ReactNode;
  /** Use a tone resolved by the caller (StateIndicator passes its dot's tone). */
  tone?: StatusTone;
};
