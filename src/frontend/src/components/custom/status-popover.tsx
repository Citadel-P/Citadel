import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Popover, PopoverAnchor, PopoverContent } from '@/components/ui/popover';
import { cn } from '@/lib/utils';
import { StateBadge } from './state-badge';
import type { StatusTone } from './status-tone';
import { useEffect, useId, useRef, useState, type ComponentType, type ReactNode } from 'react';

export type StatusAppearance = {
  Icon: ComponentType<{ className?: string }>;
  className: string;
  label: string;
  /** Tone inside the open card when it should differ from the trigger. */
  cardClassName?: string;
  badgeTone?: StatusTone;
};

/** Icon trigger with a hover/focus card, used for workload status summaries in tab actions. */
export function StatusPopover({
  title,
  ariaLabel,
  appearance,
  compact = true,
  showLabel,
  children,
}: {
  title: string;
  ariaLabel: string;
  appearance: StatusAppearance;
  compact?: boolean;
  showLabel: boolean;
  children: ReactNode;
}) {
  const { Icon, className, label } = appearance;
  const cardClassName = appearance.cardClassName ?? className;
  const [open, setOpen] = useState(false);
  const pinned = useRef(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const skipFocusOpen = useRef(false);
  const cardId = useId();
  const titleId = useId();
  const cancelClose = () => clearTimeout(closeTimer.current);
  useEffect(() => () => clearTimeout(closeTimer.current), []);

  const closeAfterLeave = () => {
    cancelClose();
    closeTimer.current = setTimeout(() => {
      if (
        !pinned.current &&
        !trigger.current?.matches(':focus') &&
        !content.current?.contains(document.activeElement)
      ) {
        setOpen(false);
      }
    }, 200);
  };

  const changeOpen = (value: boolean) => {
    cancelClose();
    pinned.current = false;
    setOpen(value);
  };

  return (
    <Popover open={open} onOpenChange={changeOpen}>
      <PopoverAnchor asChild>
        <Button
          ref={trigger}
          type="button"
          variant="ghost"
          size="icon"
          className={cn('shrink-0', compact ? 'size-6' : 'size-8', className)}
          aria-label={ariaLabel}
          aria-haspopup="dialog"
          aria-expanded={open}
          aria-controls={open ? cardId : undefined}
          onPointerEnter={(event) => {
            if (event.pointerType === 'touch') return;
            cancelClose();
            setOpen(true);
          }}
          onPointerLeave={closeAfterLeave}
          onFocus={() => {
            if (!skipFocusOpen.current) setOpen(true);
            skipFocusOpen.current = false;
          }}
          onBlur={closeAfterLeave}
          onClick={() => {
            cancelClose();
            const next = !pinned.current;
            pinned.current = next;
            setOpen(next);
          }}
          onKeyDown={(event) => {
            if (event.key === 'ArrowDown' || (event.key === 'Tab' && !event.shiftKey && open)) {
              event.preventDefault();
              content.current?.focus();
            }
          }}>
          <Icon className={cn(compact ? 'size-3.5' : 'size-4', className)} aria-hidden="true" />
        </Button>
      </PopoverAnchor>
      <PopoverContent
        ref={content}
        id={cardId}
        aria-labelledby={titleId}
        tabIndex={-1}
        align="end"
        sideOffset={8}
        collisionPadding={12}
        className="max-h-[min(37rem,var(--radix-popover-content-available-height))] w-[min(26rem,calc(100vw-1.5rem))] scroll-pt-16 overflow-y-auto overscroll-contain rounded-xl p-0 shadow-lg"
        onOpenAutoFocus={(event) => event.preventDefault()}
        onCloseAutoFocus={(event) => event.preventDefault()}
        onPointerEnter={cancelClose}
        onPointerLeave={closeAfterLeave}
        onFocus={cancelClose}
        onBlur={closeAfterLeave}
        onEscapeKeyDown={() => {
          if (document.activeElement !== trigger.current) {
            skipFocusOpen.current = true;
            trigger.current?.focus();
          }
        }}
        onInteractOutside={(event) => {
          if (event.target instanceof Node && trigger.current?.contains(event.target)) event.preventDefault();
        }}>
        <div className="sticky top-0 z-10 flex flex-wrap items-center gap-3 border-b bg-popover px-4 py-3">
          <span className="flex size-8 shrink-0 items-center justify-center rounded-lg border bg-muted/40">
            <Icon className={cn('size-4', cardClassName)} aria-hidden="true" />
          </span>
          <h2 id={titleId} className="text-sm font-semibold">
            {title}
          </h2>
          {showLabel &&
            (appearance.badgeTone ? (
              <StateBadge value={label} tone={appearance.badgeTone} className="ml-auto" />
            ) : (
              <Badge variant="secondary" className={cn('ml-auto whitespace-normal font-medium', cardClassName)}>
                {label}
              </Badge>
            ))}
        </div>
        <div className="p-4">{children}</div>
      </PopoverContent>
    </Popover>
  );
}
