import { useEffect, useId, useRef, useState, type ComponentProps } from 'react';
import type { PopoverContent } from '@/components/ui/popover';

export function useHoverPopover({ initiallyOpen = false, suspendFocus = false } = {}) {
  const [open, setOpen] = useState(initiallyOpen);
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

  const restoreFocus = () => {
    if (document.activeElement !== trigger.current) {
      skipFocusOpen.current = true;
      trigger.current?.focus();
    }
  };

  const triggerProps = {
    ref: trigger,
    'aria-haspopup': 'dialog',
    'aria-expanded': open,
    'aria-controls': open ? cardId : undefined,
    onPointerEnter(event) {
      if (event.pointerType === 'touch') return;
      cancelClose();
      setOpen(true);
    },
    onPointerLeave: closeAfterLeave,
    onFocus() {
      if (!skipFocusOpen.current && !suspendFocus) setOpen(true);
      skipFocusOpen.current = false;
    },
    onBlur: closeAfterLeave,
    onClick() {
      cancelClose();
      pinned.current = !pinned.current;
      setOpen(pinned.current);
    },
    onKeyDown(event) {
      if (event.key === 'ArrowDown' || (event.key === 'Tab' && !event.shiftKey && open)) {
        event.preventDefault();
        content.current?.focus();
      }
    },
  } satisfies ComponentProps<'button'>;

  const contentProps = {
    ref: content,
    id: cardId,
    'aria-labelledby': titleId,
    tabIndex: -1,
    align: 'end',
    sideOffset: 8,
    collisionPadding: 12,
    onOpenAutoFocus: (event) => event.preventDefault(),
    onCloseAutoFocus: (event) => event.preventDefault(),
    onPointerEnter: cancelClose,
    onPointerLeave: closeAfterLeave,
    onFocus: cancelClose,
    onBlur: closeAfterLeave,
    onEscapeKeyDown: restoreFocus,
    onInteractOutside(event) {
      if (event.target instanceof Node && trigger.current?.contains(event.target)) event.preventDefault();
    },
  } satisfies ComponentProps<typeof PopoverContent>;

  return { open, changeOpen, triggerProps, contentProps, titleId, restoreFocus };
}
