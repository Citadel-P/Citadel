import { Maximize2, Minimize2 } from 'lucide-react';
import { type ReactNode, useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import { PortalContainer } from '@/components/ui/portal-container';
import { cn } from '@/lib/utils';
import { resourceTabBarClassName } from './resource-tabs';
import { TabActionsScope, TabActionsSlot } from './tab-actions';

export function RuntimePanel({
  picker,
  terminal,
  children,
}: {
  picker: ReactNode;
  terminal: boolean;
  children: ReactNode;
}) {
  const panel = useRef<HTMLDivElement>(null);
  const [expanded, setExpanded] = useState<HTMLElement | null>(null);

  useEffect(() => {
    const element = panel.current;
    const sync = () => setExpanded(document.fullscreenElement === element ? element : null);
    document.addEventListener('fullscreenchange', sync);
    return () => document.removeEventListener('fullscreenchange', sync);
  }, []);

  useEffect(() => {
    if (!terminal && expanded && document.fullscreenElement === expanded) void document.exitFullscreen();
  }, [terminal, expanded]);

  const toggleFullscreen = async () => {
    try {
      if (expanded) await document.exitFullscreen();
      else await panel.current?.requestFullscreen();
    } catch {
      toast.error('Could not change fullscreen mode.');
    }
  };

  const expandLabel = expanded ? 'Exit fullscreen' : 'Expand terminal';

  return (
    <TabActionsScope>
      <PortalContainer.Provider value={expanded}>
        <div
          ref={panel}
          className={cn(
            'flex w-full min-w-0 flex-col',
            terminal ? '@container overflow-hidden rounded-lg border bg-sidebar [&:fullscreen]:rounded-none' : 'gap-3',
          )}>
          <div
            className={cn(
              resourceTabBarClassName,
              'gap-2 px-3 py-2',
              terminal && 'rounded-none border-0 border-b @max-sm:gap-x-1 @max-sm:px-2',
            )}>
            {picker}
            <TabActionsSlot className={terminal ? 'contents' : undefined} />
            {terminal && document.fullscreenEnabled && (
              <Button
                type="button"
                size="icon-sm"
                variant="ghost"
                className="size-8 text-muted-foreground"
                aria-label={expandLabel}
                title={expandLabel}
                onClick={toggleFullscreen}>
                {expanded ? <Minimize2 /> : <Maximize2 />}
              </Button>
            )}
          </div>
          <div
            className={cn('min-w-0', terminal && 'min-h-0 flex-1', expanded && '[&_[data-slot=exec-terminal]]:h-full')}>
            {children}
          </div>
        </div>
      </PortalContainer.Provider>
    </TabActionsScope>
  );
}
