import { EmptyValue } from '@/features/tags/components';
import { useId, type ComponentType, type ReactNode } from 'react';
import { ChevronDown, Tags } from 'lucide-react';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { truncate } from '@/lib/truncate';
import { cn } from '@/lib/utils';
import { CopyToClipboard } from './copy-to-clipboard';
import { statusBadgeClass, statusIconClass, type StatusTone } from './status-tone';

const SectionTitle = ({
  title,
  description,
  descriptionId,
}: {
  title: string;
  description?: string;
  descriptionId?: string;
}) => (
  <span className="min-w-0 flex-1 text-sm">
    <span className="font-semibold">{title}</span>
    {description && (
      <span id={descriptionId} aria-hidden={descriptionId ? true : undefined} className="text-muted-foreground">
        {' '}
        — {description}
      </span>
    )}
  </span>
);

export function DetailSection({
  title,
  description,
  icon: Icon,
  tone,
  children,
  collapse,
  actions,
  footer,
}: {
  title: string;
  description?: string;
  icon: ComponentType<{ className?: string }>;
  tone?: StatusTone;
  children: ReactNode;
  collapse?: { open: boolean; onOpenChange: (open: boolean) => void };
  actions?: ReactNode;
  footer?: ReactNode;
}) {
  const descriptionId = useId();
  const sectionClassName = cn(
    'min-w-0 overflow-hidden rounded-lg border',
    tone ? statusBadgeClass[tone] : 'bg-sidebar',
  );
  const iconClassName = cn('size-4 shrink-0', tone ? statusIconClass[tone] : 'text-muted-foreground');
  const bodyClassName = cn('min-w-0 space-y-4 p-(--surface-padding)', tone && 'text-foreground');
  if (collapse) {
    return (
      <Collapsible asChild open={collapse.open} onOpenChange={collapse.onOpenChange}>
        <section data-slot="detail-section" className={sectionClassName}>
          <h2 className="flex items-center">
            <CollapsibleTrigger
              aria-describedby={description ? descriptionId : undefined}
              className="group flex min-w-0 flex-1 items-center gap-2.5 px-(--surface-padding) py-3 text-left hover:bg-muted/30 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring">
              <Icon aria-hidden="true" className={iconClassName} />
              <SectionTitle title={title} description={description} descriptionId={descriptionId} />
              <ChevronDown
                aria-hidden="true"
                className="size-4 shrink-0 text-muted-foreground transition-transform group-data-[state=closed]:-rotate-90 motion-reduce:transition-none"
              />
            </CollapsibleTrigger>
            {actions && <span className="shrink-0 pr-(--surface-padding)">{actions}</span>}
          </h2>
          <CollapsibleContent className="border-t border-inherit">
            <div className={bodyClassName}>{children}</div>
            {footer && <div className="border-t bg-muted/30 p-(--surface-padding)">{footer}</div>}
          </CollapsibleContent>
        </section>
      </Collapsible>
    );
  }
  return (
    <section data-slot="detail-section" className={sectionClassName}>
      <div className="flex flex-wrap items-center gap-2.5 border-b border-inherit px-(--surface-padding) py-3">
        <Icon aria-hidden="true" className={iconClassName} />
        <div className="min-w-0 flex-1 basis-32 text-sm">
          <h2 className="inline font-semibold">{title}</h2>
          {description && <span className="text-muted-foreground"> — {description}</span>}
        </div>
        {actions && <div className="max-w-full">{actions}</div>}
      </div>
      <div className={bodyClassName}>{children}</div>
      {footer && <div className="border-t bg-muted/30 p-(--surface-padding)">{footer}</div>}
    </section>
  );
}

export function DetailFacts({
  items,
  resource,
  layout = 'grid',
}: {
  items: { label: string; value: ReactNode }[];
  resource?: { id: string; name: string };
  layout?: 'grid' | 'stack';
}) {
  const facts = [...items];
  if (resource?.id && resource.id !== resource.name) {
    facts.push({
      label: 'ID',
      value: (
        <CopyToClipboard
          textToCopy={resource.id}
          transform={(id) => truncate(id, 16)}
          textClassName="font-mono"
          groupClassName="[&_button]:visible [&_svg]:text-muted-foreground"
        />
      ),
    });
  }

  return (
    <dl
      className={
        layout === 'stack' ? 'min-w-0 space-y-3.5' : 'grid grid-cols-1 gap-x-6 gap-y-4 sm:grid-cols-2 xl:grid-cols-3'
      }>
      {facts.map(({ label, value }) => (
        <div key={label} className="min-w-0">
          <dt className="mb-0.5 text-xs font-medium text-muted-foreground">{label}</dt>
          <dd
            className={cn(
              'min-w-0 text-sm font-medium leading-relaxed [overflow-wrap:anywhere]',
              layout === 'stack' && 'flex min-h-6 flex-wrap items-center gap-x-2',
            )}>
            {value ?? 'Not available'}
          </dd>
        </div>
      ))}
    </dl>
  );
}

export function DetailMetadata({ items, title = 'Labels' }: { items?: Record<string, string> | null; title?: string }) {
  const entries = Object.entries(items ?? {});
  if (!entries.length) return null;
  return (
    <DetailSection title={title} icon={Tags}>
      <dl className="divide-y">
        {entries.map(([key, value]) => (
          <div
            key={key}
            className="grid min-w-0 gap-1 py-3 first:pt-0 last:pb-0 sm:grid-cols-[minmax(0,1fr)_minmax(0,2fr)] sm:gap-6">
            <dt className="text-xs font-medium text-muted-foreground [overflow-wrap:anywhere]">{key}</dt>
            <dd className="min-w-0 font-mono text-xs leading-relaxed [overflow-wrap:anywhere]">
              {value || <EmptyValue />}
            </dd>
          </div>
        ))}
      </dl>
    </DetailSection>
  );
}
