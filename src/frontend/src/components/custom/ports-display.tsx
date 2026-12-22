import { useState, type ReactNode } from 'react';
import type { HostPortBinding, WorkloadPorts } from '@/api/generated/api.types';
import { HoverCard, HoverCardContent, HoverCardTrigger } from '@/components/ui/hover-card';
import { cn } from '@/lib/utils';
import { EthernetPort, Link } from 'lucide-react';
import { OverflowCountBadge } from './common';

interface Props {
  ports?: Record<string, HostPortBinding[] | null> | null;
  /** Runtime mappings with no guaranteed browser-reachable URL. */
  published?: WorkloadPorts;
  compact?: boolean;
  maxVisible?: number;
  className?: string;
  empty?: ReactNode;
}

type PublishedPortView = {
  containerPort: string;
  bindings: HostPortBinding[];
  hostPort: string;
  url: string;
};

export function PortsDisplay({
  ports,
  published,
  compact = false,
  maxVisible = compact ? 1 : Number.POSITIVE_INFINITY,
  className,
  empty = null,
}: Props) {
  const [open, setOpen] = useState(false);
  const containerPorts = published ? [] : getPublishedPorts(ports);
  const visibleBindings = published?.bindings ?? containerPorts;
  if (!visibleBindings.length) return empty;
  const hiddenCount = Math.max(visibleBindings.length - maxVisible, 0);
  const overflow = published?.truncated ? (
    <span className="text-xs text-muted-foreground">more…</span>
  ) : (
    <OverflowCountBadge className="bg-transparent px-0" count={hiddenCount} title={`${hiddenCount} more ports`} />
  );
  const triggerClass = cn(
    'inline-flex max-w-full cursor-pointer items-center gap-2',
    compact ? 'whitespace-nowrap' : 'flex-wrap',
    className,
  );
  return (
    <HoverCard open={open} onOpenChange={setOpen} openDelay={150} closeDelay={150}>
      <HoverCardTrigger asChild>
        <div className={triggerClass}>
          {visibleBindings.slice(0, maxVisible).map((port, index) => {
            const url = 'url' in port ? port.url : undefined;
            const service = 'service' in port ? port.service : '';
            const protocol = port.containerPort.split('/')[1];
            return (
              <button
                key={`${service}:${port.containerPort}:${port.hostPort}`}
                type="button"
                aria-expanded={url ? undefined : open}
                className="inline-flex min-w-0 items-center gap-1.5 hover:underline"
                onClick={() => (url ? window.open(url, '_blank', 'noopener,noreferrer') : setOpen(true))}>
                {!published && (
                  <EthernetPort width={14} height={14} className="shrink-0 text-primary" aria-hidden="true" />
                )}
                <span className="truncate">
                  {port.hostPort}
                  {published && protocol && protocol !== 'tcp' ? `/${protocol}` : ''}
                </span>
                {published && index + 1 === maxVisible && overflow}
              </button>
            );
          })}
          {!published && overflow}
        </div>
      </HoverCardTrigger>
      <HoverCardContent className="flex max-h-72 w-fit max-w-[min(25rem,90vw)] flex-col gap-3 overflow-y-auto p-3 text-xs">
        {published?.bindings.map((port, index) => (
          <div key={`${port.service}:${port.containerPort}:${port.hostPort}`} className="space-y-1">
            {port.service && published.bindings[index - 1]?.service !== port.service && (
              <div className="font-medium break-all">{port.service}</div>
            )}
            <span className="font-mono tabular-nums">
              {port.hostPort} → {port.containerPort}
            </span>
          </div>
        ))}
        {containerPorts.map((port) => (
          <div key={`${port.containerPort}:${port.hostPort}`} className="flex flex-col gap-1">
            <button
              type="button"
              className="flex items-center gap-1 text-left hover:underline"
              onClick={() => window.open(port.url, '_blank', 'noopener,noreferrer')}>
              <Link width={12} height={10} className="shrink-0" /> {port.url}
            </button>
            {port.bindings.map((binding) => (
              <span
                key={`${port.containerPort}:${binding.hostPort ?? ''}:${binding.hostIP ?? ''}`}
                className="text-foreground/75">
                - {binding.hostIP ?? ':'}:{binding.hostPort}:{port.containerPort.toLowerCase()}
              </span>
            ))}
          </div>
        ))}
        {published?.truncated && <span>Showing the first {published.bindings.length} mappings.</span>}
      </HoverCardContent>
    </HoverCard>
  );
}

export const getPublishedPorts = (ports?: Record<string, HostPortBinding[] | null> | null): PublishedPortView[] => {
  if (!ports) return [];

  return Object.entries(ports).flatMap(([containerPort, bindings]) => {
    if (!Array.isArray(bindings)) return [];
    const publishedBindings = bindings.filter((binding) => typeof binding?.hostPort === 'string' && binding.hostPort);
    const hostPort = publishedBindings[0]?.hostPort;
    if (!hostPort) return [];

    return {
      containerPort,
      bindings: publishedBindings,
      hostPort,
      url: hostPort.endsWith('443') ? `https://localhost:${hostPort}` : `http://localhost:${hostPort}`,
    };
  });
};
