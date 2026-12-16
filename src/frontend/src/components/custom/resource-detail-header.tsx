import { ChevronDown, Ellipsis } from 'lucide-react';
import { useCallback, useId, useRef, useState, type ReactElement, type ReactNode } from 'react';
import { DialogReturnFocus } from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { useIsMobile } from '@/hooks/use-mobile';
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
  compactPreferenceKey = 'resource-mobile-header-open',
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
  compactPreferenceKey?: string;
  alignActions?: 'center' | 'start';
  className?: string;
}) {
  const collapsible = !!(description || tags || secondaryActions || footer);
  const mobile = useIsMobile();
  const preference = mobile ? compactPreferenceKey : 'resource-header-open';
  const [open, setOpen] = useLocalStorage(collapsible ? preference : undefined, !collapsible || !mobile);
  const id = useId();

  const label = open ? 'Collapse resource header' : 'Expand resource header';
  return (
    <CompactHeader.Provider value={open ? null : { primaryAction }}>
      <header className={cn('relative min-w-0 rounded-lg border', className)}>
        <div
          className={cn(
            'min-w-0 p-(--surface-padding)',
            open ? 'resource-header-expanded' : 'flex flex-wrap items-center gap-3 py-2.5',
            collapsible && 'motion-safe:transition-[padding] motion-safe:duration-200',
          )}>
          <div
            className={
              open
                ? 'contents'
                : cn('flex min-w-0 flex-1 basis-48 items-center gap-3', primaryAction && 'max-sm:basis-full')
            }>
            <span
              aria-hidden="true"
              className="[grid-area:icon] flex size-9 shrink-0 items-center justify-center rounded-lg border border-primary/15 bg-primary/5 text-primary dark:text-foreground [&_svg]:size-4.5">
              {icon}
            </span>
            <div
              id={id}
              className={cn(
                '[&_[data-slot=button]]:flex-none [&_span:has(>[data-slot=button])]:flex-none',
                open ? 'contents' : 'flex min-w-0 flex-1 flex-wrap items-center gap-x-2',
              )}>
              <div className={open ? '[grid-area:title] flex min-w-0 flex-col gap-1' : 'contents'}>
                {collapsible ? <div className="min-w-0">{children}</div> : children}
                {description && (
                  <HeaderDetails
                    id={`${id}-description`}
                    open={open}
                    className={open ? undefined : 'order-last basis-full'}>
                    {description}
                  </HeaderDetails>
                )}
              </div>
              {tags && (
                <div
                  className={cn(
                    'flex min-w-0 flex-wrap items-center gap-2 empty:hidden',
                    open ? '[grid-area:tags] pt-3 self-center' : 'max-sm:basis-full max-sm:pt-1',
                    open && (secondaryActions ? 'sm:pr-2' : '[grid-column-end:secondary-end]'),
                  )}>
                  {tags}
                </div>
              )}
            </div>
          </div>
          <div
            className={
              open
                ? 'contents'
                : 'ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2 lg:max-w-[55%] lg:shrink-0'
            }>
            {!open && primaryAction}
            <HeaderOverflow compact={!open}>
              {secondaryActions && (
                <div className="[grid-area:secondary] self-center flex min-w-0 flex-wrap items-center gap-2 pt-3 [&_[data-slot=button]]:flex-none">
                  {secondaryActions}
                </div>
              )}
              <div
                role={actionsLabel ? 'group' : undefined}
                aria-label={actionsLabel}
                className={cn(
                  '[grid-area:actions] max-lg:pt-3 lg:pl-3 flex min-w-0 lg:min-w-min flex-wrap items-center justify-end gap-3',
                  alignActions === 'start' ? 'lg:self-start lg:pt-1' : 'lg:self-center',
                )}>
                {actions}
              </div>
            </HeaderOverflow>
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
            className="absolute -bottom-px left-1/2 h-4.5 w-11 -translate-x-1/2 translate-y-1/2 rounded-full border bg-background text-muted-foreground shadow-xs transition-colors before:absolute before:-inset-x-1 before:-top-0.5 before:-bottom-1.5 max-md:before:-inset-y-2 hover:border-foreground/20 hover:bg-muted hover:text-foreground motion-reduce:transition-none"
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

// Preserve action queries and dialogs when switching between inline controls and the menu.
function HeaderOverflow({ compact, children }: { compact: boolean; children: ReactNode }) {
  const panelId = useId();
  const container = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const [shown, setShown] = useState(false);
  if (!compact && shown) setShown(false);
  const close = useCallback(() => setShown(false), []);
  useClickOutside(container, close);

  return (
    <div
      ref={container}
      className={compact ? 'relative' : 'contents'}
      data-header-trigger={compact ? '' : undefined}
      onKeyDown={(event) => {
        if (shown && event.key === 'Escape' && event.currentTarget.contains(event.target as Node)) {
          event.preventDefault();
          close();
          trigger.current?.focus();
        }
      }}
      onBlur={(event) => {
        if (
          shown &&
          event.relatedTarget &&
          !event.currentTarget.contains(event.relatedTarget) &&
          !event.currentTarget.querySelector('[aria-expanded=true][aria-haspopup]')
        )
          close();
      }}>
      {compact && (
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
      )}
      <div
        id={panelId}
        hidden={compact && !shown}
        className={compact ? undefined : 'contents'}
        data-header-overflow={compact ? '' : undefined}
        role={compact ? 'group' : undefined}
        aria-label={compact ? 'More actions' : undefined}
        onClickCapture={(event) => {
          if (!compact || !event.currentTarget.contains(event.target as Node)) return;
          const action = (event.target as HTMLElement).closest('button, a');
          if (action && action.getAttribute('aria-haspopup') !== 'menu') {
            close();
            trigger.current?.focus();
          }
        }}>
        <DialogReturnFocus.Provider value={compact ? trigger : null}>
          <ActionHintPlacement.Provider value={compact ? 'inline' : undefined}>{children}</ActionHintPlacement.Provider>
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
