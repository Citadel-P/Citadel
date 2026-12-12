import { activeIndicatorTransitionClass, useActiveIndicator } from '@/hooks/useActiveIndicator';
import { cn } from '@/lib/utils';

export const pressedSurfaceClass =
  'bg-sidebar-foreground/[0.07] shadow-[inset_0_1px_2px_rgb(0_0_0/0.1),inset_0_0_0_1px_rgb(0_0_0/0.04)] dark:bg-black/30 dark:shadow-[inset_0_1px_3px_rgb(0_0_0/0.6),inset_0_0_0_1px_rgb(0_0_0/0.3),0_1px_0_rgb(255_255_255/0.04)]';

/** Hover tint and momentary press for items whose selection is drawn by a pressed surface. */
export const pressableItemClass =
  'hover:bg-sidebar-foreground/5 active:bg-sidebar-foreground/[0.07] active:shadow-[inset_0_1px_2px_rgb(0_0_0/0.08)] dark:active:bg-black/20 dark:active:shadow-[inset_0_1px_2px_rgb(0_0_0/0.5)]';

export type ActiveIndicatorVariant = 'surface' | 'underline';

/**
 * Draws the selection marker once for a group and slides it to the element matching `activeSelector`.
 * Render it inside the positioned (and, if any, scrolling) container of the items.
 */
export function ActiveIndicator({
  activeSelector,
  variant,
  className,
}: {
  activeSelector: string;
  variant: ActiveIndicatorVariant;
  className?: string;
}) {
  const { ref, box } = useActiveIndicator<HTMLSpanElement>(activeSelector);

  let style: React.CSSProperties = { width: 0, height: 0 };
  if (box && variant === 'surface') {
    style = { width: box.width, height: box.height, transform: `translate3d(${box.x}px, ${box.y}px, 0)` };
  } else if (box) {
    // The underline spans the item's content, so it follows each item's own padding.
    const computed = getComputedStyle(box.element);
    const insetLeft = parseFloat(computed.paddingLeft) || 0;
    const insetRight = parseFloat(computed.paddingRight) || 0;
    style = {
      width: Math.max(box.width - insetLeft - insetRight, 0),
      transform: `translate3d(${box.x + insetLeft}px, 0, 0)`,
    };
  }

  return (
    <span
      ref={ref}
      aria-hidden="true"
      data-slot="active-indicator"
      data-variant={variant}
      className={cn(
        'pointer-events-none absolute left-0',
        variant === 'surface' ? cn('top-0', pressedSurfaceClass) : 'bottom-0 h-0.5 rounded-full bg-primary',
        box?.animate && activeIndicatorTransitionClass,
        !box && 'invisible',
        className,
      )}
      style={style}
    />
  );
}
