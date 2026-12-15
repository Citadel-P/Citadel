import { ChevronDown, Ellipsis } from 'lucide-react';
import { useCallback, useId, useRef, useState, type ReactElement, type ReactNode } from 'react';
import { DialogReturnFocus } from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { useLocalStorage } from '@/hooks/useLocalStorage';
import { CompactHeader } from '@/lib/context/compact-header';
import { useClickOutside } from '@/hooks/useClickOutside';
import { ActionHintPlacement } from './action-with-dialog';
import './resource-detail-header.css';
import { cn } from '@/lib/utils';

export function ResourceDetailHeader({
  icon,
  children,
  actions,
  primaryAction,
  description,
  tags,
  secondaryActions,
  footer,
  actionsLabel,
  alignActions = 'center',
  className,
}: {
  icon: ReactNode;
  children: ReactNode;
  actions: ReactNode;
  primaryAction?: ReactElement;
  description?: ReactNode;
  tags?: ReactNode;
  secondaryActions?: ReactNode;
  footer?: ReactNode;
  actionsLabel?: string;
  alignActions?: 'center' | 'start';
  className?: string;
}) {
  const collapsible = !!(description || tags || secondaryActions || footer);
  const [open, setOpen] = useLocalStorage(collapsible ? 'resource-header-open' : undefined, true);
  const id = useId();

  const label = open ? 'Collapse resource header' : 'Expand resource header';
  return (
    <CompactHeader.Provider value={open ? null : { primaryAction }}>
      <header className={cn('relative min-w-0 rounded-lg border', className)}>
        <div
          className={cn(
            'flex min-w-0 gap-3 p-(--surface-padding)',
            open ? 'flex-col lg:flex-row' : 'flex-row flex-wrap items-center',
            open && alignActions === 'start' ? 'lg:items-start' : 'lg:items-center',
            collapsible && 'motion-safe:transition-[padding] motion-safe:duration-200',
            !open && 'py-2.5',
          )}>
          <div className={cn('flex min-w-0 flex-1 items-start gap-3', !open && 'items-center basis-48')}>
            <span
              aria-hidden="true"
              className="flex size-9 shrink-0 items-center justify-center rounded-lg border border-primary/15 bg-primary/5 text-primary dark:text-foreground [&_svg]:size-4.5">
              {icon}
            </span>
            <div
              id={id}
              className="flex min-w-0 flex-1 flex-col gap-1 [&_[data-slot=button]]:flex-none [&_span:has(>[data-slot=button])]:flex-none">
              {collapsible ? (
                <div className="flex min-w-0 flex-wrap items-center gap-x-2">
                  <div className={cn('min-w-0', open && 'basis-full')}>{children}</div>
                  {description && (
                    <HeaderDetails
                      id={`${id}-description`}
                      open={open}
                      className={cn('basis-full', !open && 'order-last')}>
                      <div className="pt-1">{description}</div>
                    </HeaderDetails>
                  )}
                  {tags && (
                    <div
                      className={cn(
                        'flex min-w-0 flex-wrap items-center gap-2 empty:hidden',
                        open ? 'pt-3' : 'max-sm:basis-full max-sm:pt-1',
                      )}>
                      {tags}
                    </div>
                  )}
                  {open && secondaryActions && (
                    <div className="flex min-w-0 flex-wrap items-center gap-2 pt-3">{secondaryActions}</div>
                  )}
                </div>
              ) : (
                children
              )}
            </div>
          </div>
          <div
            role={actionsLabel ? 'group' : undefined}
            aria-label={actionsLabel}
            className={cn(
              'flex min-w-0 flex-wrap items-center justify-end lg:max-w-[55%] lg:shrink-0',
              open ? 'gap-3' : 'ml-auto gap-2',
              open && alignActions === 'start' && 'lg:pt-1',
            )}>
            {open ? (
              actions
            ) : (
              <>
                {primaryAction}
                <HeaderOverflow>
                  {secondaryActions}
                  {actions}
                </HeaderOverflow>
              </>
            )}
          </div>
        </div>
        {footer && (
          <HeaderDetails id={`${id}-footer`} open={open}>
            <div className="rounded-b-lg border-t px-(--surface-padding) pt-2 pb-3">{footer}</div>
          </HeaderDetails>
        )}
        {collapsible && (
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            className="absolute -bottom-px left-1/2 h-4.5 w-11 -translate-x-1/2 translate-y-1/2 rounded-full border bg-background text-muted-foreground shadow-xs transition-colors before:absolute before:-inset-x-1 before:-top-0.5 before:-bottom-1.5 hover:border-foreground/20 hover:bg-muted hover:text-foreground motion-reduce:transition-none"
            aria-label={label}
            title={label}
            aria-expanded={open}
            aria-controls={footer ? `${id} ${id}-footer` : id}
            onClick={() => setOpen(!open)}>
            <ChevronDown
              aria-hidden="true"
              className={cn('size-3.5 motion-safe:transition-transform motion-safe:duration-200', open && 'rotate-180')}
            />
          </Button>
        )}
      </header>
    </CompactHeader.Provider>
  );
}

// Only hide the panel. Its actions own dialogs that must survive dismissal.
function HeaderOverflow({ children }: { children: ReactNode }) {
  const panelId = useId();
  const container = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const [shown, setShown] = useState(false);
  const close = useCallback(() => setShown(false), []);
  useClickOutside(container, close);

  return (
    <div
      ref={container}
      className="relative"
      data-header-trigger=""
      onKeyDown={(event) => {
        if (shown && event.key === 'Escape' && event.currentTarget.contains(event.target as Node)) {
          event.preventDefault();
          close();
          trigger.current?.focus();
        }
      }}
      onBlur={(event) => {
        if (
          event.relatedTarget &&
          !event.currentTarget.contains(event.relatedTarget) &&
          !event.currentTarget.querySelector('[aria-expanded=true][aria-haspopup]')
        )
          close();
      }}>
      <Button
        ref={trigger}
        type="button"
        variant="ghost"
        size="icon-sm"
        aria-label="More actions"
        aria-expanded={shown}
        aria-controls={panelId}
        className="text-muted-foreground aria-expanded:bg-muted aria-expanded:text-foreground"
        onClick={() => setShown(!shown)}>
        <Ellipsis />
      </Button>
      <div
        id={panelId}
        hidden={!shown}
        data-header-overflow=""
        role="group"
        aria-label="More actions"
        onClickCapture={(event) => {
          if (!event.currentTarget.contains(event.target as Node)) return;
          const action = (event.target as HTMLElement).closest('button, a');
          if (action && action.getAttribute('aria-haspopup') !== 'menu') {
            close();
            trigger.current?.focus();
          }
        }}>
        <DialogReturnFocus.Provider value={trigger}>
          <ActionHintPlacement.Provider value="inline">{children}</ActionHintPlacement.Provider>
        </DialogReturnFocus.Provider>
      </div>
    </div>
  );
}

// Keep the description editor mounted so closing the header preserves an unsaved draft.
function HeaderDetails({
  id,
  open,
  className,
  children,
}: {
  id: string;
  open: boolean;
  className?: string;
  children: ReactNode;
}) {
  return (
    <div
      id={id}
      inert={!open}
      aria-hidden={!open}
      className={cn(
        'grid min-w-0 motion-safe:transition-[grid-template-rows,opacity] motion-safe:duration-200 ease-out',
        open ? 'grid-rows-[1fr] opacity-100' : 'grid-rows-[0fr] opacity-0',
        className,
      )}>
      <div className="min-h-0 overflow-clip [overflow-clip-margin:4px]">{children}</div>
    </div>
  );
}
