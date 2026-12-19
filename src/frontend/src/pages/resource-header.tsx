import { useIsMobile } from '@/hooks/use-mobile';
import { PageHeader } from '@/components/custom/page-header';
import { PluralResourceMap, ResourceType } from '@/api/types';
import { SearchField } from '@/components/custom/search-field';
import type { HeaderOptions } from './types';
import { type AddAction, inSentence, ResourceAddButton } from './resource-empty-state';
import { Button } from '@/components/ui/button';
import { ResourceTagFilter } from '@/features/tags/components';
import { ResourcePlatformFilter } from '@/features/platforms/platform-filter';
import { cn, humanizeResourceLabel } from '@/lib/utils';
import { ListFilter } from 'lucide-react';
import { useId, useState, type ReactNode } from 'react';

const singular = (label: string) => label.replace(/ies$/, 'y').replace(/s$/, '');

export function resourceAddAction(
  type: string,
  header: HeaderOptions,
  disabled: boolean,
  onAdd: () => void,
): AddAction | undefined {
  if (header.showAdd === false) return undefined;
  return { title: header.addButtonTitle ?? `Add ${humanizeResourceLabel(type)}`, disabled, onAdd };
}

type ResourceHeaderProps = HeaderOptions & {
  type: string;
  Panel?: React.FC;
  /** When embedded, the collection selector replaces the page heading. */
  toolbarControl?: ReactNode;
  count?: number;
  total?: number;
  icon?: React.ComponentType<{ className?: string }>;
  add?: AddAction;
  activeFilterCount?: number;
  onSearch: (query: string) => void;
  searchKey?: number;
};

export const ResourceHeader = ({
  type,
  variant,
  joined = false,
  Panel,
  toolbarControl,
  count,
  total,
  Details,
  icon,
  title,
  subtitle,
  itemLabel,
  showSearch = true,
  showTagFilter,
  showPlatformFilter,
  add,
  Filters,
  activeFilterCount = 0,
  Extra,
  Actions,
  onSearch,
  searchKey,
}: ResourceHeaderProps) => {
  const mobile = useIsMobile();
  const [filtersOpen, setFiltersOpen] = useState(false);
  const filtersId = useId();
  const Icon = icon;
  const defaultTitle = humanizeResourceLabel(PluralResourceMap[type as ResourceType] ?? type);
  const countLabel = itemLabel ?? title ?? defaultTitle;
  const compactCount = mobile && !!Filters && !!Extra;
  const countNoun = inSentence((total ?? count) === 1 ? singular(countLabel) : countLabel);
  const searchLabel = inSentence(countLabel);
  const headerActions = (add || Actions) && (
    <>
      {add && <ResourceAddButton action={add} />}
      {Actions && <Actions />}
    </>
  );
  return (
    <div className="space-y-(--section-gap)">
      {!toolbarControl && (
        <div className={cn(variant === 'card' && 'rounded-lg border bg-sidebar p-(--surface-padding)')}>
          <PageHeader
            title={title ?? defaultTitle}
            description={subtitle}
            icon={Icon && <Icon className="size-5" />}
            actions={headerActions}
          />
          {Details && (
            <div className="mt-3 sm:pl-14">
              <Details />
            </div>
          )}
        </div>
      )}
      {(toolbarControl || showSearch || showTagFilter || showPlatformFilter || Filters || Extra) && (
        <div
          role="region"
          aria-label={`${title ?? defaultTitle} filters`}
          className={cn(
            'flex min-w-0 flex-wrap items-center gap-2 rounded-lg border border-border bg-sidebar p-3',
            joined && 'relative -mb-(--section-gap) rounded-b-none',
          )}>
          {toolbarControl}
          {showSearch && (
            <SearchField
              key={searchKey}
              placeholder={`Search ${searchLabel}…`}
              className="mb-0 w-full sm:w-72"
              onSearch={onSearch}
            />
          )}
          {count !== undefined && (
            <span
              aria-live="polite"
              className={cn(
                'text-sm whitespace-nowrap text-muted-foreground tabular-nums',
                compactCount && 'rounded-sm bg-muted px-1.5 py-0.5 text-xs',
              )}>
              {total !== undefined && total !== count ? `${count} of ${total}` : count}{' '}
              {compactCount ? <span className="sr-only">{countNoun}</span> : countNoun}
            </span>
          )}
          <div
            className={cn(
              'flex min-w-0 flex-wrap items-center gap-2 sm:ml-auto',
              !showSearch && 'w-full sm:w-auto',
              mobile && Filters && 'contents',
            )}>
            {mobile && Filters && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                className={showSearch ? 'ml-auto' : undefined}
                aria-label={activeFilterCount ? `Filters, ${activeFilterCount} active` : 'Filters'}
                aria-expanded={filtersOpen}
                aria-controls={filtersId}
                onClick={() => setFiltersOpen(!filtersOpen)}>
                <ListFilter /> Filters
                {activeFilterCount > 0 && (
                  <span className="rounded-sm bg-primary/10 px-1.5 text-xs text-primary">{activeFilterCount}</span>
                )}
              </Button>
            )}
            <div
              id={filtersId}
              hidden={mobile && !!Filters && !filtersOpen}
              className={
                mobile && Filters
                  ? cn('order-last basis-full flex-wrap items-center gap-2 border-t pt-2', filtersOpen && 'flex')
                  : 'contents'
              }>
              {showTagFilter && <ResourceTagFilter />}
              {showPlatformFilter && <ResourcePlatformFilter />}
              {Filters && <Filters />}
            </div>
            {Extra && <Extra />}
            {toolbarControl && headerActions}
          </div>
          {Panel && (
            <div className="-mt-2 basis-full">
              <Panel />
            </div>
          )}
        </div>
      )}
    </div>
  );
};
