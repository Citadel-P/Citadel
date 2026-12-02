import { PageHeader } from '@/components/custom/page-header';
import { PluralResourceMap, ResourceType } from '@/api/types';
import { SearchField } from '@/components/custom/search-field';
import { humanizeResourceLabel, inSentence } from './resource-empty-state';
import { Button } from '@/components/ui/button';
import { ResourceTagFilter } from '@/features/tags/components';
import { ResourcePlatformFilter } from '@/features/platforms/platform-filter';
import { cn } from '@/lib/utils';
import { Plus } from 'lucide-react';

const singular = (label: string) => label.replace(/ies$/, 'y').replace(/s$/, '');

type ResourceHeaderProps = {
  type: string;
  variant?: 'plain' | 'card';
  joined?: boolean;
  Panel?: React.FC;
  count?: number;
  total?: number;
  Details?: React.FC;
  icon?: React.ComponentType<{ className?: string }>;
  title?: string;
  subtitle?: string;
  itemLabel?: string;
  showSearch?: boolean;
  showAdd?: boolean;
  showTagFilter?: boolean;
  showPlatformFilter?: boolean;
  addDisabled?: boolean;
  addButtonTitle?: string;
  Extra?: React.FC;
  Actions?: React.FC;
  onSearch: (query: string) => void;
  /** Changing this resets the search field, e.g. after clearing filters. */
  searchKey?: number;
  onAdd: () => void;
};

export const ResourceHeader = ({
  type,
  variant,
  joined = false,
  Panel,
  count,
  total,
  Details,
  icon,
  title,
  subtitle,
  itemLabel,
  showSearch,
  showAdd,
  showTagFilter,
  showPlatformFilter,
  addDisabled,
  addButtonTitle,
  Extra,
  Actions,
  onSearch,
  searchKey,
  onAdd,
}: ResourceHeaderProps) => {
  const Icon = icon;
  const defaultTitle = humanizeResourceLabel(PluralResourceMap[type as ResourceType] ?? type);
  const countLabel = itemLabel ?? title ?? defaultTitle;
  const searchLabel = inSentence(countLabel);
  return (
    <div className="space-y-(--section-gap)">
      <div className={cn(variant === 'card' && 'rounded-lg border bg-card p-(--surface-padding) shadow-xs')}>
        <PageHeader
          title={title ?? defaultTitle}
          description={subtitle}
          icon={Icon && <Icon className="size-5" />}
          actions={
            (showAdd || Actions) && (
              <>
                {showAdd && (
                  <Button type="button" onClick={onAdd} disabled={addDisabled}>
                    <Plus className="h-3 w-3" /> {addButtonTitle ?? `Add ${humanizeResourceLabel(type)}`}
                  </Button>
                )}
                {Actions && <Actions />}
              </>
            )
          }
        />
        {Details && (
          <div className="mt-3 sm:pl-14">
            <Details />
          </div>
        )}
      </div>
      {(showSearch || showTagFilter || showPlatformFilter || Extra) && (
        <div
          role="region"
          aria-label={`${title ?? defaultTitle} filters`}
          className={cn(
            'flex min-w-0 flex-wrap items-center gap-2 rounded-lg border p-3',
            joined ? 'relative -mb-(--section-gap) rounded-b-none border-border bg-sidebar' : 'bg-card shadow-xs',
          )}>
          {showSearch && (
            <SearchField
              key={searchKey}
              placeholder={`Search ${searchLabel}…`}
              className={cn('mb-0 w-full sm:w-72', joined && '[&_input]:bg-transparent [&_input]:shadow-none')}
              onSearch={onSearch}
            />
          )}
          {count !== undefined && (
            <span aria-live="polite" className="text-sm whitespace-nowrap text-muted-foreground tabular-nums">
              {total !== undefined && total !== count ? `${count} of ${total}` : count}{' '}
              {inSentence((total ?? count) === 1 ? singular(countLabel) : countLabel)}
            </span>
          )}
          <div
            className={cn('flex min-w-0 flex-wrap items-center gap-2 sm:ml-auto', !showSearch && 'w-full sm:w-auto')}>
            {showTagFilter && <ResourceTagFilter />}
            {showPlatformFilter && <ResourcePlatformFilter />}
            {Extra && <Extra />}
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
