import { useAppearance } from '@/lib/appearance/appearance-context';
import { cn } from '@/lib/utils';
import { DismissableLayerBranch } from '@radix-ui/react-dismissable-layer';
import { CircleAlert, CircleCheck, Info, TriangleAlert, X } from 'lucide-react';
import { useLayoutEffect, useRef } from 'react';
import { Toaster as Sonner, useSonner, type ToasterProps, type ToastT } from 'sonner';
import './sonner.css';

const Toaster = ({
  className,
  toastOptions,
  icons,
  duration = 4000,
  position = 'bottom-right',
  ...props
}: ToasterProps) => {
  const { effectiveMode: theme } = useAppearance();
  const section = useRef<HTMLElement>(null);
  const toastIds = useRef(new WeakMap<HTMLElement, ToastT['id']>());
  const { toasts } = useSonner();
  const lifetime = toastOptions?.duration ?? duration;

  useLayoutEffect(() => {
    const root = section.current;
    if (!root) return;
    const syncVisibility = () => root.toggleAttribute('data-paused', document.hidden);
    syncVisibility();
    document.addEventListener('visibilitychange', syncVisibility);
    return () => document.removeEventListener('visibilitychange', syncVisibility);
  }, []);

  // Sonner prepends new toasts and keys them by ID. Remember that ID on first
  // render because exiting toasts can outlive their entry in useSonner.
  useLayoutEffect(() => {
    const byId = new Map(toasts.map((toast) => [toast.id, toast]));
    section.current?.querySelectorAll<HTMLElement>('[data-sonner-toaster]').forEach((stack) => {
      const placement = `${stack.dataset.yPosition}-${stack.dataset.xPosition}`;
      const items = toasts.filter((item) => item.toasterId === props.id && (item.position ?? position) === placement);
      stack.querySelectorAll<HTMLElement>('[data-sonner-toast]').forEach((node, index) => {
        const id = toastIds.current.get(node);
        const item = id === undefined ? items[index] : byId.get(id);
        if (!item) return;
        toastIds.current.set(node, item.id);
        const ms = item.duration || lifetime;
        const timed = item.type !== 'loading' && Number.isFinite(ms) && ms > 0;
        node.toggleAttribute('data-countdown', timed);
        node.style.setProperty('--toast-lifetime', timed ? `${ms}ms` : null);
      });
    });
  }, [toasts, lifetime, props.id, position]);

  return (
    // Radix disables body pointer events during a modal. Keep only the toast
    // interactive and exclude its clicks from outside-dismiss handling.
    <DismissableLayerBranch style={{ display: 'contents', pointerEvents: 'auto' }}>
      <Sonner
        ref={section}
        duration={duration}
        position={position}
        theme={theme}
        closeButton
        richColors={false}
        className={cn('citadel-toaster', className)}
        icons={{
          success: <CircleCheck className="size-4" aria-hidden="true" />,
          error: <CircleAlert className="size-4" aria-hidden="true" />,
          info: <Info className="size-4" aria-hidden="true" />,
          warning: <TriangleAlert className="size-4" aria-hidden="true" />,
          close: <X className="size-3.5" aria-hidden="true" />,
          ...icons,
        }}
        toastOptions={{
          closeButtonAriaLabel: 'Dismiss notification',
          ...toastOptions,
        }}
        {...props}
      />
    </DismissableLayerBranch>
  );
};

export { Toaster };
