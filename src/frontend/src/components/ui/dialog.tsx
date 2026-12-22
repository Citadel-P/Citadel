import * as React from 'react';
import * as DialogPrimitive from '@radix-ui/react-dialog';
import { XIcon } from 'lucide-react';

import { cn } from '@/lib/utils';
import { Button } from './button';
import { PortalContainer } from './portal-container';

// A disclosure can hide the original trigger while its dialog is open.
export const DialogReturnFocus = React.createContext<React.RefObject<HTMLElement | null> | null>(null);

function Dialog({ ...props }: React.ComponentProps<typeof DialogPrimitive.Root>) {
  return <DialogPrimitive.Root data-slot="dialog" {...props} />;
}

function DialogTrigger({ ...props }: React.ComponentProps<typeof DialogPrimitive.Trigger>) {
  return <DialogPrimitive.Trigger data-slot="dialog-trigger" {...props} />;
}

function DialogPortal({ ...props }: React.ComponentProps<typeof DialogPrimitive.Portal>) {
  const container = React.useContext(PortalContainer);
  return <DialogPrimitive.Portal data-slot="dialog-portal" container={container ?? undefined} {...props} />;
}

function DialogClose({ ...props }: React.ComponentProps<typeof DialogPrimitive.Close>) {
  return <DialogPrimitive.Close data-slot="dialog-close" {...props} />;
}

function DialogOverlay({ className, ...props }: React.ComponentProps<typeof DialogPrimitive.Overlay>) {
  return (
    <DialogPrimitive.Overlay
      data-slot="dialog-overlay"
      className={cn(
        'fixed inset-0 z-50 bg-black/35 backdrop-blur-[2px] dark:bg-black/55 motion-safe:data-[state=closed]:animate-out motion-safe:data-[state=open]:animate-in data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0',
        className,
      )}
      {...props}
    />
  );
}

function DialogContent({
  className,
  children,
  showCloseButton = true,
  scrollBody = false,
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Content> & {
  showCloseButton?: boolean;
  /** Keep the header and actions outside an independently scrolling body. */
  scrollBody?: boolean;
}) {
  const returnFocus = React.useContext(DialogReturnFocus);
  return (
    <DialogPortal data-slot="dialog-portal">
      <DialogOverlay />
      <DialogPrimitive.Content
        data-slot="dialog-content"
        data-scroll-body={scrollBody || undefined}
        onCloseAutoFocus={
          returnFocus
            ? (event) => {
                if (returnFocus.current) {
                  event.preventDefault();
                  returnFocus.current.focus();
                }
              }
            : undefined
        }
        className={cn(
          'group/dialog surface-form-controls scrollbar-transparent-track fixed top-1/2 left-1/2 z-50 grid grid-cols-1 max-h-[calc(100dvh-2rem)] w-full max-w-[calc(100%-2rem)] -translate-x-1/2 -translate-y-1/2 gap-4 overflow-y-auto overscroll-contain rounded-lg border border-border bg-sidebar p-(--surface-padding) text-sm text-foreground shadow-xl duration-150 motion-safe:data-[state=closed]:animate-out motion-safe:data-[state=open]:animate-in data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0 data-[state=closed]:zoom-out-[0.98] data-[state=open]:zoom-in-[0.98] sm:max-w-lg',
          '[&_[data-slot=input]]:h-(--control-height) [&_[data-slot=label]]:font-normal',
          scrollBody && 'flex flex-col gap-0 p-0',
          className,
        )}
        {...props}>
        <DialogReturnFocus.Provider value={null}>{children}</DialogReturnFocus.Provider>
        {showCloseButton && (
          <DialogClose asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label="Close"
              className="absolute top-[calc(var(--surface-padding)-0.375rem)] right-[calc(var(--surface-padding)-0.375rem)] size-8 text-muted-foreground hover:text-foreground motion-reduce:transition-none">
              <XIcon aria-hidden="true" />
            </Button>
          </DialogClose>
        )}
      </DialogPrimitive.Content>
    </DialogPortal>
  );
}

function DialogHeader({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="dialog-header"
      className={cn(
        'flex min-w-0 shrink-0 flex-col gap-1 text-left',
        'group-data-[scroll-body]/dialog:border-b group-data-[scroll-body]/dialog:border-border/60 group-data-[scroll-body]/dialog:p-(--surface-padding)',
        className,
      )}
      {...props}
    />
  );
}

// A positioned body keeps absolute descendants (including screen-reader hints)
// inside its own scroll area instead of extending the outer dialog.
function DialogBody({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="dialog-body"
      className={cn(
        'relative min-h-0 group-data-[scroll-body]/dialog:overflow-y-auto group-data-[scroll-body]/dialog:overscroll-contain group-data-[scroll-body]/dialog:p-(--surface-padding)',
        className,
      )}
      {...props}
    />
  );
}

function DialogFooter({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="dialog-footer"
      className={cn(
        'flex min-w-0 shrink-0 flex-col-reverse gap-2 border-t border-border/60 pt-3 sm:flex-row sm:flex-wrap sm:justify-end',
        'group-data-[scroll-body]/dialog:px-(--surface-padding) group-data-[scroll-body]/dialog:pb-3',
        className,
      )}
      {...props}
    />
  );
}

function DialogTitle({
  className,
  icon: Icon,
  children,
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Title> & {
  icon?: React.ComponentType<{ className?: string }>;
}) {
  return (
    <DialogPrimitive.Title
      data-slot="dialog-title"
      className={cn('pr-8 text-md font-medium leading-5 wrap-anywhere', Icon && 'flex items-start gap-2', className)}
      {...props}>
      {Icon ? (
        <>
          <Icon aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
          <span className="min-w-0">{children}</span>
        </>
      ) : (
        children
      )}
    </DialogPrimitive.Title>
  );
}

function DialogDescription({ className, ...props }: React.ComponentProps<typeof DialogPrimitive.Description>) {
  return (
    <DialogPrimitive.Description
      data-slot="dialog-description"
      className={cn('text-sm leading-5 wrap-anywhere text-muted-foreground', className)}
      {...props}
    />
  );
}

export {
  Dialog,
  DialogBody,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogOverlay,
  DialogPortal,
  DialogTitle,
  DialogTrigger,
};
