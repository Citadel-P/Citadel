import { ChevronDown, CircleAlert } from 'lucide-react';
import { type ComponentType, type ReactNode, useLayoutEffect, useRef, useState } from 'react';
import { cn } from '@/lib/utils';
import { statusIndicatorClass } from './status-tone';
import './form-navigation.css';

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
        'flex min-h-(--control-height) w-full items-center gap-2 rounded-md py-1.5 pr-2 pl-4 text-sm transition-colors focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring motion-reduce:transition-none',
        active ? 'text-primary' : 'text-muted-foreground hover:text-foreground',
      )}
      onClick={(event) => {
        event.preventDefault();
        onSelect(item.id, item.error);
      }}>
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

const heading = 'flex min-h-(--control-height) items-center py-1.5 pr-2 pl-4 text-sm font-medium text-foreground';

function NavigationSection({ section, current, onSelect }: NavigationProps & { section: FormNavigationSection }) {
  const disclosure = useRef<HTMLDetailsElement>(null);
  const active = section.items.some((item) => item.id === current) ? current : undefined;
  const hasError = section.items.some((item) => item.error);
  useLayoutEffect(() => {
    if (disclosure.current && (active || hasError)) disclosure.current.open = true;
  }, [active, hasError]);

  const links = (
    <div className={section.title ? 'ml-3' : undefined}>
      {section.items.map((item) => (
        <FormNavigationLink key={item.id} item={item} current={current} onSelect={onSelect} />
      ))}
    </div>
  );
  if (section.key.toLowerCase() === 'advanced') {
    return (
      <details ref={disclosure} open className="group/section">
        <summary
          className={cn(
            heading,
            'cursor-pointer list-none justify-between gap-1 rounded-md focus-visible:-outline-offset-2 focus-visible:outline-ring [&::-webkit-details-marker]:hidden',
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

// Follow the actual heading boundaries so wrapping, density and collapsed groups
// all use the same path. Clip a second stroke to the current link as it moves.
function NavigationRail({ current }: { current?: string }) {
  const rail = useRef<SVGSVGElement>(null);
  const [track, setTrack] = useState({ path: '', clip: '' });

  useLayoutEffect(() => {
    const content = rail.current!.parentElement!;
    const list = content.parentElement!;
    const measure = () => {
      if (!list.clientHeight) return;
      const origin = content.getBoundingClientRect().top;
      const groups = content.querySelectorAll<HTMLElement>(':scope > div, :scope > details');
      let path = 'M1.5 0';
      groups.forEach((group, index) => {
        const heading = group.querySelector(':scope > p, :scope > summary');
        if (!heading) return;
        const start = heading.getBoundingClientRect().bottom - origin;
        const end = group.getBoundingClientRect().bottom - origin;
        if (end - start < 12) return;
        path += ` V${start - 6} c0 8 12 4 12 12`;
        if (index < groups.length - 1) path += ` V${end - 6} c0 8 -12 4 -12 12`;
      });
      path += ` V${content.clientHeight}`;

      const link = content.querySelector('[aria-current="location"]');
      const active = link?.closest('details:not([open])')?.querySelector('summary') ?? link;
      const rect = active?.getBoundingClientRect();
      let clip = '';
      if (rect?.height && rect.bottom <= origin + content.clientHeight + 1) {
        // Keep both edges relative to the top as the group below grows or shrinks.
        clip = `inset(${rect.top - origin + 5}px 0 calc(100% - ${rect.bottom - origin - 5}px) 0)`;
        // Only scroll the navigation viewport, including while Advanced expands.
        const bounds = list.getBoundingClientRect();
        if (rect.top < bounds.top) list.scrollTop += rect.top - bounds.top;
        else if (rect.bottom > bounds.bottom) list.scrollTop += rect.bottom - bounds.bottom;
      }
      setTrack((previous) => (previous.path === path && previous.clip === clip ? previous : { path, clip }));
    };
    const observer = new ResizeObserver(measure);
    observer.observe(list);
    observer.observe(content);
    measure();
    return () => observer.disconnect();
  }, [current]);

  return (
    <svg
      ref={rail}
      aria-hidden="true"
      className="pointer-events-none absolute inset-y-0 left-0 h-full w-4 fill-none [clip-path:inset(5px_0)]">
      <path d={track.path} className="stroke-border" />
      {track.clip && (
        <path
          d={track.path}
          className="stroke-primary stroke-2 motion-safe:transition-[clip-path] motion-safe:duration-300 motion-safe:ease-out"
          style={{ clipPath: track.clip }}
        />
      )}
    </svg>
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
  return (
    <aside className="hidden w-54 shrink-0 self-stretch xl:block">
      {/* Leave room for bottom padding and the floating Back to top button on the right. */}
      <div
        className={cn(
          'sticky top-(--form-nav-top) flex max-h-[calc(100dvh-var(--layout-header-height)-var(--form-nav-top)-var(--content-padding-y)-3rem)] flex-col gap-3',
          edit ? '[--form-nav-top:3.75rem]' : '[--form-nav-top:0.75rem]',
        )}>
        <nav
          aria-label={`${title ?? 'Form'} sections`}
          className="form-navigation scrollbar-transparent-track min-h-0 overflow-y-auto">
          <div className="relative">
            <NavigationRail current={current} />
            {sections.map((section) => (
              <NavigationSection key={section.key} section={section} current={current} onSelect={onSelect} />
            ))}
          </div>
        </nav>
        {children && (
          <div data-slot="form-sidebar-actions" className="flex shrink-0 flex-col gap-2 border-t pt-3">
            {children}
          </div>
        )}
      </div>
    </aside>
  );
}
