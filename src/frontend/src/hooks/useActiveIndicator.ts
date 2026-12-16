import { useLayoutEffect, useRef, useState } from 'react';

export type ActiveIndicatorBox = {
  element: HTMLElement;
  x: number;
  y: number;
  width: number;
  height: number;
  animate: boolean;
};

/**
 * Tracks the element matching `activeSelector` inside the indicator's parent, which must be the positioning
 * (and, when it scrolls, the scrolling) container. The box animates only when the active element changes.
 */
export function useActiveIndicator<T extends HTMLElement>(activeSelector: string) {
  const ref = useRef<T>(null);
  const [box, setBox] = useState<ActiveIndicatorBox | null>(null);

  useLayoutEffect(() => {
    const container = ref.current?.parentElement;
    if (!container) return;

    let current: HTMLElement | null = null;
    const resizeObserver = new ResizeObserver(() => measure(true));

    function measure(resized = false) {
      const target = container!.querySelector<HTMLElement>(activeSelector);
      const targetChanged = target !== current;
      if (targetChanged) {
        if (current) resizeObserver.unobserve(current);
        if (target) resizeObserver.observe(target);
        current = target;
      }
      if (!target) {
        setBox(null);
        return;
      }
      const containerRect = container!.getBoundingClientRect();
      const targetRect = target.getBoundingClientRect();
      const x = targetRect.left - containerRect.left + container!.scrollLeft;
      const y = targetRect.top - containerRect.top + container!.scrollTop;
      const { width, height } = targetRect;
      // Reveal a restored tab without scrolling the surrounding page or fighting manual swipes.
      const list = container!;
      if ((targetChanged || resized) && list.scrollWidth > list.clientWidth) {
        if (x < list.scrollLeft) list.scrollLeft = x;
        else if (x + width > list.scrollLeft + list.clientWidth) list.scrollLeft = x + width - list.clientWidth;
      }
      setBox((previous) => {
        if (!targetChanged && previous && previous.x === x && previous.y === y) {
          if (previous.width === width && previous.height === height) return previous;
        }
        return { element: target, x, y, width, height, animate: targetChanged && previous !== null };
      });
    }

    resizeObserver.observe(container);
    const mutationObserver = new MutationObserver(() => measure());
    mutationObserver.observe(container, {
      subtree: true,
      attributes: true,
      attributeFilter: ['data-active', 'data-state'],
    });
    measure();

    return () => {
      resizeObserver.disconnect();
      mutationObserver.disconnect();
    };
  }, [activeSelector]);

  return { ref, box };
}

export const activeIndicatorTransitionClass =
  'transition-[transform,width,height] duration-300 ease-[cubic-bezier(0.22,1,0.36,1)] motion-reduce:transition-none';
