import { ChevronDown, CircleAlert } from 'lucide-react';
import { type ComponentType, type ReactNode, useLayoutEffect, useRef } from 'react';
import { cn } from '@/lib/utils';
import { statusIndicatorClass } from './status-tone';

export type FormNavigationHint = {
  icon: ComponentType<{ className?: string }>;
  count?: number;
  enabled?: boolean;
};

export type FormNavigationItem = {
  id: string;
  label: string;
  dirty: boolean;
  error: boolean;
  navigation?: FormNavigationHint;
};

export type FormNavigationSection = {
  key: string;
  title?: string;
  items: FormNavigationItem[];
};

type NavigationProps = {
  current?: string;
  onSelect: (id: string, error: boolean) => void;
};

export function FormNavigationIcon({ item }: { item: FormNavigationItem }) {
  const Icon = item.navigation?.icon;
  return Icon ? <Icon aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" /> : null;
}

function FormNavigationLink({ item, current, onSelect }: NavigationProps & { item: FormNavigationItem }) {
  const active = current === item.id;
  const count = item.navigation?.count;
  const enabled = item.navigation?.enabled;
  const state = item.error ? 'Needs attention' : item.dirty ? 'Edited' : enabled ? 'Enabled' : undefined;
  return (
    <a
      href={`#${item.id}`}
      aria-label={[item.label, state].filter(Boolean).join(', ')}
      aria-description={count != null && count > 0 ? String(count) : undefined}
      aria-current={active ? 'location' : undefined}
      className={cn(
        'relative flex min-h-(--control-height) w-full items-center gap-2 rounded-l-md py-1.5 pr-4 pl-2.5 text-sm transition-colors focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring motion-reduce:transition-none',
        active
          ? 'font-medium text-sidebar-foreground after:absolute after:inset-y-1.5 after:right-0 after:w-0.5 after:rounded-full after:bg-primary/80'
          : 'text-sidebar-foreground/80 hover:bg-sidebar-accent hover:text-sidebar-foreground',
      )}
      onClick={(event) => {
        event.preventDefault();
        onSelect(item.id, item.error);
      }}>
      <FormNavigationIcon item={item} />
      <span className="min-w-0 flex-1 wrap-anywhere">{item.label}</span>
      {item.error ? (
        <span title="Needs attention" className="shrink-0 text-destructive">
          <CircleAlert aria-hidden="true" className="size-3.5" />
        </span>
      ) : (
        <>
          {item.dirty ? (
            <span title="Edited" className="size-1.5 shrink-0 rounded-full bg-primary" />
          ) : enabled ? (
            <span title="Enabled" className={cn('size-1.5 shrink-0 rounded-full', statusIndicatorClass.success)} />
          ) : null}
          {count != null && count > 0 && (
            <span className="shrink-0 text-right text-xs tabular-nums text-muted-foreground">{count}</span>
          )}
        </>
      )}
    </a>
  );
}

const heading =
  'flex min-h-7 items-center pl-2.5 pr-4 text-2xs font-medium uppercase tracking-wider text-muted-foreground';

function NavigationSection({ section, current, onSelect }: NavigationProps & { section: FormNavigationSection }) {
  const disclosure = useRef<HTMLDetailsElement>(null);
  const active = section.items.some((item) => item.id === current) ? current : undefined;
  const hasError = section.items.some((item) => item.error);
  useLayoutEffect(() => {
    if (disclosure.current && (active || hasError)) disclosure.current.open = true;
  }, [active, hasError]);

  const links = (
    <div className="flex flex-col gap-0.5">
      {section.items.map((item) => (
        <FormNavigationLink key={item.id} item={item} current={current} onSelect={onSelect} />
      ))}
    </div>
  );
  if (section.key.toLowerCase() === 'advanced') {
    return (
      <details
        ref={disclosure}
        open
        className="group/section border-t border-sidebar-border pt-2 first:border-t-0 first:pt-0">
        <summary
          className={cn(
            heading,
            'cursor-pointer list-none justify-between gap-1 rounded-md hover:bg-sidebar-accent focus-visible:outline-ring [&::-webkit-details-marker]:hidden',
          )}>
          {section.title}
          {hasError && (
            <CircleAlert
              className="ml-auto size-3.5 text-destructive group-open/section:hidden"
              aria-label="Needs attention"
            />
          )}
          <ChevronDown
            aria-hidden="true"
            className="size-3.5 shrink-0 -rotate-90 transition-transform duration-150 ease-out group-open/section:rotate-0 motion-reduce:transition-none"
          />
        </summary>
        {links}
      </details>
    );
  }
  return (
    <div>
      {section.title && <p className={heading}>{section.title}</p>}
      {links}
    </div>
  );
}

export function FormSidebar({
  title,
  sections,
  current,
  onSelect,
  edit,
  children,
}: NavigationProps & {
  title?: string;
  sections: FormNavigationSection[];
  edit: boolean;
  children?: ReactNode;
}) {
  const nav = useRef<HTMLElement>(null);

  // Only move the link list. scrollIntoView here would also move the form itself.
  useLayoutEffect(() => {
    const list = nav.current!;
    const revealCurrent = () => {
      const link = list.querySelector('[aria-current="location"]');
      if (!link || !list.clientHeight) return;
      const rect = link.getBoundingClientRect();
      const bounds = list.getBoundingClientRect();
      if (rect.top < bounds.top) list.scrollTop += rect.top - bounds.top;
      else if (rect.bottom > bounds.bottom) list.scrollTop += rect.bottom - bounds.bottom;
    };
    revealCurrent();
    const observer = new ResizeObserver(revealCurrent);
    observer.observe(list);
    return () => observer.disconnect();
  }, [current]);

  return (
    <aside className="hidden w-50 shrink-0 self-stretch border-r border-sidebar-border xl:block">
      {/* Leave room for the page's bottom padding so the sticky panel stays below the edit tabs at scroll end. */}
      <div
        className={cn(
          'sticky top-(--form-nav-top) -mr-px flex max-h-[calc(100dvh-var(--layout-header-height)-var(--form-nav-top)-var(--content-padding-y))] flex-col',
          edit ? '[--form-nav-top:3.75rem]' : '[--form-nav-top:0.75rem]',
        )}>
        <nav
          ref={nav}
          aria-label={`${title ?? 'Form'} sections`}
          className="scrollbar-transparent-track min-h-0 space-y-3 overflow-y-auto">
          {sections.map((section) => (
            <NavigationSection key={section.key} section={section} current={current} onSelect={onSelect} />
          ))}
        </nav>
        {children && (
          <div
            data-slot="form-sidebar-actions"
            className="mt-3 mr-3 flex shrink-0 flex-col gap-2 border-t border-sidebar-border pt-3">
            {children}
          </div>
        )}
      </div>
    </aside>
  );
}
