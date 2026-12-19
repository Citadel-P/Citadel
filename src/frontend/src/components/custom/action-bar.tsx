import { ResourceType } from '@/api/types';
import { useLayoutContext } from '@/lib/context/layout-context';
import { useSelectedResources } from '@/lib/atoms';
import { cn, formatActivityEvent, pluralize } from '@/lib/utils';
import { ButtonActionComponent, ButtonGroupComponent } from '@/pages/types';
import { ButtonGroup } from '@/components/ui/button-group';
import { CheckCheck, Ellipsis, X } from 'lucide-react';
import { CompactHeader } from '@/lib/context/compact-header';
import { useContext, useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { useTableSelectionReset } from '@/components/ui/table-selection';
import { useIsMobile } from '@/hooks/use-mobile';
import { useClickOutside } from '@/hooks/useClickOutside';
import { ActionHintPlacement } from './action-with-dialog';
import './action-bar.css';

// Disabled actions wrap their button in a tooltip trigger.
const RESPONSIVE_BUTTON_GROUP_CLASS = [
  'grid w-full grid-cols-2 gap-2 [&>*]:w-full [&>*]:max-w-none [&>*]:rounded-sm! [&>*]:border-l!',
  '[&>*>button]:w-full [&>*>button]:max-w-none [&>*>button]:rounded-sm! [&>*>button]:border-l!',
  'max-sm:[&>*]:min-w-0 max-sm:[&_button]:min-w-0 max-sm:[&_button]:gap-1 max-sm:[&_button]:px-1.5 max-sm:[&_button]:whitespace-normal',
  'sm:flex sm:w-fit sm:gap-0 sm:[&>*]:w-auto sm:[&>*]:max-w-47.5',
  'sm:[&>*:not(:first-child)]:rounded-l-none! sm:[&>*:not(:first-child)]:border-l-0! sm:[&>*:not(:last-child)]:rounded-r-none!',
  'sm:[&>*>button]:w-auto sm:[&>*>button]:max-w-47.5',
  'sm:[&>*:not(:first-child)>button]:rounded-l-none! sm:[&>*:not(:first-child)>button]:border-l-0! sm:[&>*:not(:last-child)>button]:rounded-r-none!',
].join(' ');

export function resourceGroupActions<T>(type: ResourceType, actions: Record<string, ButtonGroupComponent<T>>) {
  const buttons = Object.values(actions);
  return function GroupActions({ items }: { items: T[] }) {
    return <ActionBar type={type} items={items} actions={buttons} />;
  };
}

const selectionLabel = (label: string, total?: number) => (total === 1 ? label : pluralize(label));

export const ActionBar = <T,>({
  type,
  items,
  actions,
  standaloneActions = [],
  getSelectedCount,
}: {
  type: ResourceType;
  items: T[];
  actions: ButtonGroupComponent<T>[];
  standaloneActions?: ButtonGroupComponent<T>[];
  getSelectedCount?: (selectedItems: T[]) => number;
}) => {
  const [selectedRows, _] = useSelectedResources<T>(type);

  return (
    <GenericActionBar
      selectedItems={selectedRows}
      allItems={items}
      resource={type}
      actions={actions}
      standaloneActions={standaloneActions}
      getSelectedCount={getSelectedCount}
    />
  );
};

export const GenericActionBar = <T,>(props: ActionBarProps<T>) => {
  // Retain the last selection only for the exit transition. Selection changes
  // while open must not replay the entrance or reset a confirmation.
  const [last, setLast] = useState(props.selectedItems);
  const leaving = !props.selectedItems?.length;
  if (!leaving && last !== props.selectedItems) setLast(props.selectedItems);
  if (!last?.length) return null;
  return <SelectionToolbar {...props} selectedItems={last} leaving={leaving} onExited={setLast} />;
};

function SelectionToolbar<T>({
  selectedItems,
  allItems,
  resource,
  actions,
  standaloneActions = [],
  selectedCount,
  resourceLabel,
  getSelectedCount,
  leaving,
  onExited,
}: ActionBarProps<T> & { selectedItems: T[]; leaving: boolean; onExited: (value: undefined) => void }) {
  const { sidebarMinimized } = useLayoutContext();
  const mobile = useIsMobile();
  const reset = useTableSelectionReset();
  const toolbar = useRef<HTMLDivElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  const panelId = useId();
  const menu = mobile ? 'Actions' : 'More';
  const [openMenu, setOpenMenu] = useState<typeof menu | null>(null);
  const expanded = openMenu === menu;
  const close = useCallback(() => setOpenMenu(null), []);
  useClickOutside(toolbar, close);
  // The phone menu and desktop overflow contain different actions.
  if (openMenu && !expanded) setOpenMenu(null);

  useLayoutEffect(() => {
    const bar = toolbar.current;
    const container = bar?.parentElement;
    if (!bar || !container) return;

    // Sonner's default 356px toast, 24px viewport inset and a 12px gap.
    const observer = new ResizeObserver(() => {
      const sideSpace = (container.clientWidth - bar.offsetWidth) / 2;
      bar.toggleAttribute('data-toast-fits', sideSpace >= 356 + 24 + 12);
    });
    observer.observe(container);
    observer.observe(bar);
    return () => observer.disconnect();
  }, []);

  useLayoutEffect(() => {
    if (!leaving) return;
    const exit = toolbar.current
      ?.getAnimations?.()
      .find((animation) => 'animationName' in animation && animation.animationName === 'selection-slide-out');
    // No animation under reduced motion. A fresh selection cancels this exit.
    if (!exit) {
      onExited(undefined);
      return;
    }
    const finish = () => onExited(undefined);
    exit.addEventListener('finish', finish);
    exit.addEventListener('cancel', finish);
    return () => {
      exit.removeEventListener('finish', finish);
      exit.removeEventListener('cancel', finish);
    };
  }, [leaving, onExited]);

  useEffect(() => {
    if (leaving) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing || event.repeat) return;
      if (document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]')) return;
      if (expanded && toggle.current) {
        close();
        toggle.current.focus();
      } else if (!(
        event.target instanceof HTMLElement &&
        event.target.closest('input:not([type=checkbox]), textarea, [contenteditable=true]')
      )) {
        reset?.current?.();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [close, expanded, leaving, reset]);

  const count = selectedCount ?? getSelectedCount?.(selectedItems) ?? selectedItems.length;
  const total = allItems?.length;
  const label = selectionLabel(resourceLabel ?? formatActivityEvent(resource).toLowerCase(), total ?? count);
  const description = `${count}${total === undefined ? '' : ' of ' + total} ${label} selected.`;
  const hasActions = actions.length + standaloneActions.length > 0;
  const overflow = actions.length + standaloneActions.length > 3;
  const extra = overflow ? [...standaloneActions, ...actions.slice(3)] : [];

  const hint = leaving ? 'silent' : mobile && expanded ? 'inline' : undefined;
  const disclosure = (
    <Button
      ref={toggle}
      type="button"
      variant="ghost"
      size="sm"
      aria-expanded={expanded}
      aria-controls={panelId}
      onClick={() => setOpenMenu(expanded ? null : menu)}
      className="text-xs">
      <Ellipsis />
      {menu}
    </Button>
  );

  return (
    <div
      data-slot="action-bar"
      inert={leaving}
      aria-hidden={leaving || undefined}
      className={cn(
        'pointer-events-none fixed inset-x-0 bottom-4 z-40 flex justify-center px-3 motion-safe:transition-[left] motion-safe:duration-200 md:bottom-6',
        sidebarMinimized ? 'lg:left-[var(--sidebar-width-icon)]' : 'lg:left-[var(--sidebar-width)]',
      )}>
      <div
        ref={toolbar}
        className="selection-toolbar pointer-events-auto relative flex max-w-full items-center gap-2 rounded-xl border border-foreground/15 bg-popover p-2 text-popover-foreground shadow-lg">
        <div
          role="status"
          aria-atomic="true"
          title={description}
          className="flex shrink-0 items-center gap-2 rounded-lg bg-primary/10 px-3 py-2 text-xs font-medium text-primary">
          <CheckCheck className="size-4" aria-hidden="true" />
          <span aria-hidden="true" className="tabular-nums">
            {count} selected
          </span>
          <span className="sr-only">{description}</span>
        </div>
        {hasActions && (
          <>
            <span aria-hidden="true" className="h-5 w-px bg-border" />
            {mobile && disclosure}
            {/* Keep each action mounted so resizing or closing More preserves its confirmation dialog. */}
            <ActionHintPlacement.Provider value={hint ?? (expanded && overflow ? 'silent' : 'top')}>
              <div
                id={mobile ? panelId : undefined}
                hidden={mobile && !expanded}
                className={mobile ? 'selection-popup left-1/2 -translate-x-1/2' : 'contents'}>
                {!overflow && standaloneActions.map((Action, id) => <Action key={id} resources={selectedItems} />)}
                <div role="group" aria-label="Selection actions" className="selection-actions">
                  {actions.slice(0, 3).map((Action, id) => (
                    <Action key={id} resources={selectedItems} />
                  ))}
                </div>
                {!mobile && overflow && disclosure}
                {overflow && (
                  <div
                    id={mobile ? undefined : panelId}
                    hidden={!mobile && !expanded}
                    className={mobile ? 'contents' : 'selection-popup right-0'}>
                    <ActionHintPlacement.Provider value={hint ?? 'left'}>
                      {extra.map((Action, id) => (
                        <Action key={id} resources={selectedItems} />
                      ))}
                    </ActionHintPlacement.Provider>
                  </div>
                )}
              </div>
            </ActionHintPlacement.Provider>
          </>
        )}
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label="Clear selection"
          aria-keyshortcuts="Escape"
          className="shrink-0 text-muted-foreground"
          onClick={() => reset?.current?.()}>
          <X />
        </Button>
      </div>
    </div>
  );
}

export const GenericActionBarButtons = <T,>({
  actions,
  standaloneActions = [],
  resource,
}: {
  actions: ButtonActionComponent<any>[];
  standaloneActions?: ButtonActionComponent<any>[];
  resource: T;
}) => {
  const compact = useContext(CompactHeader);
  const primary = compact?.primaryAction?.type;
  return (
    <div className="grid w-full min-w-0 grid-cols-2 gap-2 sm:flex sm:w-auto sm:flex-wrap sm:items-center sm:justify-end">
      {standaloneActions.map(
        (Action, id) =>
          Action !== primary && (
            <div
              className={compact ? undefined : 'col-span-2 flex min-w-0 [&>*]:w-full sm:col-span-1 sm:[&>*]:w-auto'}
              key={id}>
              <Action resource={resource} />
            </div>
          ),
      )}
      <ButtonGroup
        orientation={compact ? null : undefined}
        className={compact ? undefined : cn('col-span-2', RESPONSIVE_BUTTON_GROUP_CLASS)}>
        {actions.map((Action, id) => Action !== primary && <Action resource={resource} key={id} />)}
      </ButtonGroup>
    </div>
  );
};

interface ActionBarProps<T> {
  resource: ResourceType;
  allItems: T[] | undefined;
  selectedItems: T[] | undefined;
  actions: ButtonGroupComponent<T>[];
  standaloneActions?: ButtonGroupComponent<T>[];
  selectedCount?: number;
  getSelectedCount?: (selectedItems: T[]) => number;
  resourceLabel?: string;
}
