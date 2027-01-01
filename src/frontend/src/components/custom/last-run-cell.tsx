import { resolveBadgeTone } from './status-resolver';
import { statusIconClass } from './status-tone';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { PlayCircle } from 'lucide-react';
import type { ReactNode } from 'react';

export function LastRunCell({
  status,
  children,
  labelPrefix = 'Last run',
}: {
  status?: string;
  children?: ReactNode;
  labelPrefix?: string;
}) {
  if (!status) return <span className="text-sm text-muted-foreground">No runs</span>;

  const label = status.replace(/([a-z])([A-Z])/g, '$1 $2').toLowerCase();
  const displayStatus = label.charAt(0).toUpperCase() + label.slice(1);
  const iconColor = statusIconClass[resolveBadgeTone(status, 'run')];

  return (
    <div className="inline-flex items-center gap-2 text-sm">
      <Tooltip>
        <TooltipTrigger asChild>
          <span role="img" aria-label={`${labelPrefix}: ${displayStatus}`} className="inline-flex">
            <PlayCircle aria-hidden="true" className={`size-3.5 ${iconColor}`} />
          </span>
        </TooltipTrigger>
        <TooltipContent>{displayStatus}</TooltipContent>
      </Tooltip>
      {children}
    </div>
  );
}
