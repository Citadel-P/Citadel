import * as React from 'react';
import * as SheetPrimitive from '@radix-ui/react-dialog';
import { Minus, XIcon } from 'lucide-react';

import { cn } from '@/lib/utils';
import { Button } from './button';
import { DialogOverlay } from './dialog';
import { PortalContainer } from './portal-container';

function Sheet({ ...props }: React.ComponentProps<typeof SheetPrimitive.Root>) {
  return <SheetPrimitive.Root data-slot="sheet" {...props} />;
}

function SheetTrigger({ ...props }: React.ComponentProps<typeof SheetPrimitive.Trigger>) {
  return <SheetPrimitive.Trigger data-slot="sheet-trigger" {...props} />;
}

function SheetClose({ ...props }: React.ComponentProps<typeof SheetPrimitive.Close>) {
  return <SheetPrimitive.Close data-slot="sheet-close" {...props} />;
}

function SheetPortal({ ...props }: React.ComponentProps<typeof SheetPrimitive.Portal>) {
  const container = React.useContext(PortalContainer);
  return <SheetPrimitive.Portal data-slot="sheet-portal" container={container ?? undefined} {...props} />;
}

function SheetContent({
  className,
  children,
  side = 'right',
  onMinimize,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Content> & {
  onMinimize?: () => void;
  side?: 'top' | 'right' | 'bottom' | 'left';
}) {
  return (
    <SheetPortal>
      <DialogOverlay data-slot="sheet-overlay" />
      <SheetPrimitive.Content
        data-slot="sheet-content"
        className={cn(
          'flat-form-controls scrollbar-transparent-track fixed z-50 flex max-h-dvh min-w-0 flex-col gap-4 overflow-y-auto overscroll-contain border-border bg-sidebar text-foreground duration-200 ease-in-out motion-safe:data-[state=closed]:animate-out motion-safe:data-[state=open]:animate-in',
          side === 'right' &&
            'motion-safe:data-[state=closed]:slide-out-to-right motion-safe:data-[state=open]:slide-in-from-right inset-y-0 right-0 h-full w-3/4 border-l sm:max-w-sm',
          side === 'left' &&
            'motion-safe:data-[state=closed]:slide-out-to-left motion-safe:data-[state=open]:slide-in-from-left inset-y-0 left-0 h-full w-3/4 border-r sm:max-w-sm',
          side === 'top' &&
            'motion-safe:data-[state=closed]:slide-out-to-top motion-safe:data-[state=open]:slide-in-from-top inset-x-0 top-0 h-auto border-b',
          side === 'bottom' &&
            'motion-safe:data-[state=closed]:slide-out-to-bottom motion-safe:data-[state=open]:slide-in-from-bottom inset-x-0 bottom-0 h-auto border-t',
          onMinimize && '[&_[data-slot=sheet-header]]:pr-24',
          className,
        )}
        {...props}>
        {children}
        {onMinimize && (
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            title="Minimize operation"
            aria-label="Minimize operation"
            onClick={onMinimize}
            className="absolute top-3 right-12 text-muted-foreground motion-reduce:transition-none">
            <Minus aria-hidden="true" />
          </Button>
        )}
        <SheetClose asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label="Close"
            className="absolute top-3 right-3 text-muted-foreground motion-reduce:transition-none">
            <XIcon aria-hidden="true" />
          </Button>
        </SheetClose>
      </SheetPrimitive.Content>
    </SheetPortal>
  );
}

function SheetHeader({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="sheet-header"
      className={cn('flex shrink-0 flex-col gap-1.5 border-b p-4 pr-12', className)}
      {...props}
    />
  );
}

function SheetFooter({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="sheet-footer"
      className={cn('mt-auto flex shrink-0 flex-col gap-2 border-t p-4', className)}
      {...props}
    />
  );
}

function SheetTitle({ className, ...props }: React.ComponentProps<typeof SheetPrimitive.Title>) {
  return (
    <SheetPrimitive.Title
      data-slot="sheet-title"
      className={cn('text-base font-semibold leading-tight text-foreground', className)}
      {...props}
    />
  );
}

function SheetDescription({ className, ...props }: React.ComponentProps<typeof SheetPrimitive.Description>) {
  return (
    <SheetPrimitive.Description
      data-slot="sheet-description"
      className={cn('text-muted-foreground text-sm', className)}
      {...props}
    />
  );
}

export { Sheet, SheetTrigger, SheetClose, SheetContent, SheetHeader, SheetFooter, SheetTitle, SheetDescription };
