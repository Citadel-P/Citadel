import { useState, type ReactNode } from 'react';
import { useHoverPopover } from './use-hover-popover';
import { Activity } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Popover, PopoverAnchor, PopoverContent } from '@/components/ui/popover';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription } from '@/components/ui/dialog';
import { cn } from '@/lib/utils';

type HealthCardProps = {
  title: string;
  resourceName: string;
  triggerLabel: string;
  triggerVariant?: 'inline' | 'icon';
  triggerClassName?: string;
  trigger: ReactNode;
  placeholder?: ReactNode;
  status: ReactNode;
  summary: ReactNode;
  renderDetails?: () => ReactNode;
  initiallyOpen?: boolean;
};

/** Shared health presentation; each resource supplies its evidence and authorized details. */
export function HealthCard({
  title,
  resourceName,
  triggerLabel,
  triggerVariant = 'inline',
  triggerClassName,
  trigger: triggerContent,
  placeholder,
  status,
  summary,
  renderDetails,
  initiallyOpen = false,
}: HealthCardProps) {
  const [detailsOpen, setDetailsOpen] = useState(false);
  const { open, changeOpen, triggerProps, contentProps, titleId, restoreFocus } = useHoverPopover({
    initiallyOpen,
    suspendFocus: detailsOpen,
  });

  if (placeholder && !open && !detailsOpen) return placeholder;

  return (
    <>
      <Popover open={open} onOpenChange={changeOpen}>
        <PopoverAnchor asChild>
          <Button
            {...triggerProps}
            type="button"
            variant="ghost"
            size={triggerVariant === 'icon' ? 'icon' : 'sm'}
            className={cn(
              triggerVariant === 'icon'
                ? 'size-8'
                : 'flex h-auto w-fit gap-1.5 rounded-sm p-0 has-[>svg]:px-0 hover:bg-transparent dark:hover:bg-transparent',
              triggerClassName,
            )}
            aria-label={triggerLabel}>
            {triggerContent}
          </Button>
        </PopoverAnchor>
        <PopoverContent
          {...contentProps}
          className="max-h-[min(32rem,var(--radix-popover-content-available-height))] w-[min(26rem,calc(100vw-1.5rem))] overflow-y-auto overscroll-contain rounded-xl p-0 shadow-lg">
          <div className="flex items-center gap-3 border-b bg-muted/20 px-4 py-3">
            <h2 id={titleId} className="text-sm font-semibold">
              {title}
            </h2>
            <span className="ml-auto">{status}</span>
          </div>
          <div className="p-4">{summary}</div>
          {renderDetails && (
            <div className="border-t px-4 py-3">
              <Button
                variant="outline"
                size="sm"
                className="w-full"
                onClick={() => {
                  changeOpen(false);
                  setDetailsOpen(true);
                }}>
                View details
              </Button>
            </div>
          )}
        </PopoverContent>
      </Popover>
      {renderDetails && (
        <Dialog open={detailsOpen} onOpenChange={setDetailsOpen}>
          <DialogContent
            className="flex max-h-[calc(100dvh-2rem)] flex-col gap-0 overflow-hidden p-0 sm:max-w-3xl"
            onCloseAutoFocus={(event) => {
              event.preventDefault();
              restoreFocus();
            }}>
            <DialogHeader className="shrink-0 flex-row items-center gap-3 border-b px-4 py-4 pr-12 text-left sm:px-6 sm:pr-12">
              <span className="flex size-10 shrink-0 items-center justify-center rounded-lg border bg-muted/40 text-muted-foreground">
                <Activity className="size-5" aria-hidden="true" />
              </span>
              <div className="min-w-0 space-y-1">
                <DialogTitle className="text-base">Health details</DialogTitle>
                <DialogDescription className="break-words text-xs">{resourceName}</DialogDescription>
              </div>
            </DialogHeader>
            <div className="min-h-0 flex-1 overflow-y-auto p-4 sm:p-6">{detailsOpen && renderDetails()}</div>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}
