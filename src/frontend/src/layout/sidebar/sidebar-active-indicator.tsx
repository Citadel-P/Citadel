import { useLayoutEffect, useRef, useState } from 'react';
import { sidebarActiveSurfaceClass } from '@/components/ui/sidebar';
import { cn } from '@/lib/utils';

type IndicatorBox = { x: number; y: number; width: number; height: number; animate: boolean };

const activeButtonSelector = '[data-sidebar="menu-button"][data-active="true"]';

export function SidebarActiveIndicator({ activeKey }: { activeKey?: string }) {
  const ref = useRef<HTMLSpanElement>(null);
  const previousKey = useRef(activeKey);
  const [box, setBox] = useState<IndicatorBox | null>(null);

  useLayoutEffect(() => {
    const container = ref.current?.parentElement;
    if (!container) return;

    const measure = (animate: boolean) => {
      const target = container.querySelector<HTMLElement>(activeButtonSelector);
      if (!target) {
        setBox(null);
        return;
      }
      const containerRect = container.getBoundingClientRect();
      const targetRect = target.getBoundingClientRect();
      const next = {
        x: targetRect.left - containerRect.left + container.scrollLeft,
        y: targetRect.top - containerRect.top + container.scrollTop,
        width: targetRect.width,
        height: targetRect.height,
      };
      // Slide only from a visible box to a different item; layout changes snap.
      setBox((current) => ({ ...next, animate: animate && current !== null }));
    };

    const keyChanged = previousKey.current !== activeKey;
    previousKey.current = activeKey;
    measure(keyChanged);

    const observer = new ResizeObserver(() => measure(false));
    observer.observe(container);
    const target = container.querySelector<HTMLElement>(activeButtonSelector);
    if (target) observer.observe(target);
    return () => observer.disconnect();
  }, [activeKey]);

  return (
    <span
      ref={ref}
      aria-hidden="true"
      data-sidebar-active-indicator=""
      className={cn(
        'pointer-events-none absolute left-0 top-0 rounded-lg',
        sidebarActiveSurfaceClass,
        box?.animate &&
          'transition-[transform,width,height] duration-300 ease-[cubic-bezier(0.22,1,0.36,1)] motion-reduce:transition-none',
        !box && 'invisible',
      )}
      style={
        box
          ? { width: box.width, height: box.height, transform: `translate3d(${box.x}px, ${box.y}px, 0)` }
          : { width: 0, height: 0 }
      }
    />
  );
}
