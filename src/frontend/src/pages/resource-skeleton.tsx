import { AppContent } from '@/components/custom/app-content';
import type { ReactNode } from 'react';
import { ResourceDetailHeader } from '@/components/custom/resource-detail-header';
import { Skeleton } from '@/components/ui/skeleton';
import { TableSkeleton } from '@/components/ui/table-skeleton';
import { cn } from '@/lib/utils';
import type { ResourceType } from '@/api/types';

type ListVariant = 'list' | 'platform' | 'tabbed-list' | 'tabbed-form';
type Variant = ListVariant | 'add' | 'edit' | 'profile' | 'license' | 'detail' | 'runtime' | 'page';

export function listSkeletonVariant(type: ResourceType): ListVariant {
  switch (type) {
    case 'Platform':
      return 'platform';
    case 'Access':
    case 'User':
    case 'Team':
    case 'Role':
    case 'ServiceAccount':
      return 'tabbed-list';
    case 'Instance':
    case 'Updates':
      return 'tabbed-form';
    default:
      return 'list';
  }
}

export function ResourceCardsSkeleton() {
  return (
    <div role="status" aria-label="Loading platforms" className="space-y-(--section-gap)">
      <span className="sr-only">Loading platforms…</span>
      <PlatformCards />
    </div>
  );
}

function PlatformCards() {
  return (
    <div aria-hidden="true" className="space-y-(--section-gap)">
      {[0, 1].map((index) => (
        <div
          key={index}
          className="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-3 rounded-lg border p-(--surface-padding) 2xl:grid-cols-[auto_minmax(15rem,1fr)_minmax(18rem,0.9fr)_minmax(17rem,0.9fr)_auto] 2xl:gap-x-5">
          <Skeleton className="size-12 rounded-full" />
          <div className="min-w-0 space-y-2">
            <Skeleton className="h-4 w-36 max-w-full" />
            <Skeleton className="h-3 w-48 max-w-full" />
          </div>
          <div className="col-span-2 grid grid-cols-3 gap-3 2xl:col-span-1">
            {[0, 1, 2].map((metric) => (
              <div key={metric} className="min-w-0 space-y-2">
                <Skeleton className="h-3 w-14 max-w-full" />
                <Skeleton className="h-1 w-full" />
              </div>
            ))}
          </div>
          <Skeleton className="col-span-2 h-(--control-height) w-full max-w-64 2xl:col-span-1" />
          <Skeleton className="hidden size-6 2xl:block" />
        </div>
      ))}
    </div>
  );
}

function HeaderSkeleton({
  bordered,
  withDescription,
  withActions,
  withTags,
  withSummary,
}: {
  bordered: boolean;
  withDescription: boolean;
  withActions: boolean;
  withTags: boolean;
  withSummary: boolean;
}) {
  const title = (
    <div className="flex min-w-0 flex-wrap items-center gap-2">
      <Skeleton className="h-6 w-40 max-w-full sm:w-52" />
      {bordered && <Skeleton className="h-5 w-16" />}
    </div>
  );
  const description = withDescription && <Skeleton className="mt-1 h-3 w-full max-w-64" />;
  const actions = withActions && (
    <div className="flex flex-wrap gap-2">
      <Skeleton className="h-(--control-height) w-24" />
      {bordered && <Skeleton className="h-(--control-height) w-28" />}
    </div>
  );

  if (bordered) {
    return (
      <ResourceDetailHeader
        icon={<Skeleton className="size-4.5 bg-primary/15" />}
        actions={actions}
        description={withTags && description}
        footer={
          withSummary && (
            <div className="@container">
              <div className="grid grid-cols-2 gap-3 @min-[48rem]:grid-cols-[1fr_1.5fr_1.1fr_1fr_1.2fr]">
                {[0, 1, 2, 3, 4].map((item) => (
                  <div key={item} className="min-w-0 space-y-2 py-1">
                    <Skeleton className="h-3 w-16 max-w-full" />
                    <Skeleton className="h-3 w-24 max-w-full" />
                  </div>
                ))}
              </div>
            </div>
          )
        }
        tags={
          withTags && (
            <>
              <Skeleton className="h-(--control-height) w-8" />
              <Skeleton className="h-(--control-height) w-24" />
            </>
          )
        }>
        {title}
        {!withTags && description}
      </ResourceDetailHeader>
    );
  }
  return (
    <div className="flex min-w-0 flex-col gap-(--section-gap) sm:flex-row sm:items-center sm:justify-between">
      <div className={cn('flex min-w-0 gap-3', withDescription ? 'items-start' : 'items-center')}>
        <div className="flex size-9 shrink-0 items-center justify-center rounded-lg border border-primary/15 bg-primary/5">
          <Skeleton className="size-4.5 bg-primary/15" />
        </div>
        <div className="min-w-0 space-y-2">
          {title}
          {description}
        </div>
      </div>
      {actions}
    </div>
  );
}

function ToolbarSkeleton({ joined = false, control }: { joined?: boolean; control?: ReactNode }) {
  return (
    <div
      className={cn(
        'flex flex-wrap items-center justify-between gap-2 p-3',
        joined ? 'border-b' : 'rounded-lg border',
      )}>
      {control ? (
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          {control}
          <Skeleton className="h-(--control-height) w-48 max-w-full sm:w-72" />
        </div>
      ) : (
        <Skeleton className="h-(--control-height) w-full sm:w-72" />
      )}
      <div className="flex gap-2">
        <Skeleton className="h-(--control-height) w-20" />
        <Skeleton className="h-(--control-height) w-24" />
      </div>
    </div>
  );
}

function TabsSkeleton() {
  return (
    <div className="flex h-[calc(var(--control-height)+0.5rem+2px)] min-w-0 items-center gap-4 overflow-hidden rounded-lg border px-3 sm:gap-7 sm:px-4">
      {['w-12', 'w-16', 'w-12', 'w-20'].map((width, index) => (
        <div key={index} className="flex shrink-0 items-center gap-2">
          <Skeleton className="hidden size-4 md:block" />
          <Skeleton className={cn('h-3', width)} />
        </div>
      ))}
    </div>
  );
}

function OverviewSkeleton({ license }: { license: boolean }) {
  const actions = license ? ['w-40', 'w-36'] : ['w-64', 'w-48', 'w-36', 'w-44'];
  const rows = license ? ['w-20', 'w-20', 'w-20', 'w-20', 'w-20'] : ['w-40', 'w-60', 'w-52'];
  return (
    <div className="grid min-w-0 gap-(--section-gap) xl:grid-cols-2">
      {['account', 'preferences', 'security'].map((card) => (
        <div key={card} className={cn('min-w-0 rounded-lg border bg-card', card === 'security' && 'xl:col-span-2')}>
          <div className="border-b px-(--surface-padding) py-3.5">
            <Skeleton className="h-4 w-24" />
          </div>
          <div className="divide-y px-(--surface-padding)">
            {card === 'account' ? (
              <>
                <div className="flex items-center gap-3 py-(--surface-padding)">
                  <Skeleton className="size-11 shrink-0" />
                  <div className="min-w-0 space-y-2">
                    <Skeleton className="h-4 w-28 max-w-full" />
                    <Skeleton className="h-3 w-44 max-w-full" />
                  </div>
                </div>
                {(license ? [0] : [0, 1]).map((row) => (
                  <div key={row} className="grid grid-cols-2 gap-4 py-(--surface-padding)">
                    <Skeleton className="h-10 w-24 max-w-full" />
                    <Skeleton className="h-10 w-28 max-w-full" />
                  </div>
                ))}
              </>
            ) : (
              (card === 'preferences' ? actions : rows).map((width, index) => (
                <div key={index} className="flex min-h-16 flex-wrap items-center justify-between gap-2 py-3">
                  <Skeleton className="h-3 w-24" />
                  <Skeleton className={cn('h-(--control-height) max-w-full', width)} />
                </div>
              ))
            )}
          </div>
        </div>
      ))}
    </div>
  );
}

function FormSkeleton({
  add = false,
  startWithImage,
  compactControl,
}: {
  add?: boolean;
  startWithImage?: boolean;
  compactControl?: boolean;
}) {
  const section = 'pt-6 pb-4 first:pt-0 last:pb-0';
  return (
    <div className={cn('flex min-w-0 flex-col', add ? 'gap-6' : 'gap-(--section-gap)')}>
      <div className={cn('xl:hidden', add && 'rounded-lg border bg-sidebar p-3')}>
        <Skeleton className="h-(--control-height) w-full border" />
      </div>
      <div className="flex min-w-0 items-start gap-(--section-gap)">
        <div className="resource-form-surface min-w-0 flex-1 divide-y divide-border/50">
          <div className={cn('space-y-2', section)}>
            <div className="flex flex-col items-start gap-2 py-1">
              <Skeleton className="h-3 w-16" />
            </div>
            {startWithImage ? (
              <>
                <Skeleton className="h-(--control-height) w-48 max-w-full" />
                <Skeleton className="mt-4 h-3 w-24" />
                <Skeleton className="h-(--control-height) w-full max-w-lg border" />
              </>
            ) : compactControl ? (
              <Skeleton className="h-(--control-height) w-44 max-w-full border" />
            ) : (
              <Skeleton className="h-(--control-height) w-full max-w-lg border" />
            )}
          </div>
          <div className={cn('space-y-4', section)}>
            <div className="py-1">
              <Skeleton className="h-3 w-24" />
            </div>
            {['w-20', 'w-28'].map((width) => (
              <div key={width} className="space-y-2">
                <div className="py-1">
                  <Skeleton className={cn('h-3', width)} />
                </div>
                <Skeleton className="h-(--control-height) w-full max-w-lg border" />
              </div>
            ))}
          </div>
        </div>
        <aside className="hidden w-54 shrink-0 space-y-3 xl:block">
          <div className="pl-4">
            <div className="flex h-(--control-height) items-center">
              <Skeleton className="h-3 w-14" />
            </div>
            {['w-16', 'w-12', 'w-20', 'w-14', 'w-24'].map((width) => (
              <div key={width} className="flex h-(--control-height) items-center pl-3">
                <Skeleton className={cn('h-3', width)} />
              </div>
            ))}
          </div>
          {add && (
            <div className="border-t pt-3">
              <Skeleton className="h-(--control-height) w-full" />
            </div>
          )}
        </aside>
      </div>
    </div>
  );
}

function FactsSkeleton() {
  return (
    <div className="overflow-hidden rounded-lg border">
      <div className="flex items-center gap-2.5 border-b px-(--surface-padding) py-3">
        <Skeleton className="size-4" />
        <Skeleton className="h-4 w-36" />
      </div>
      <div className="grid grid-cols-1 gap-x-6 gap-y-4 p-(--surface-padding) sm:grid-cols-2 xl:grid-cols-3">
        {[0, 1, 2, 3, 4, 5].map((fact) => (
          <div key={fact} className="space-y-1.5">
            <Skeleton className="h-3 w-16" />
            <Skeleton className="h-4 w-28" />
          </div>
        ))}
      </div>
    </div>
  );
}

export function ResourceSkeleton({
  variant = 'list',
  resourceType,
  embedded = false,
  toolbarControl,
}: {
  variant?: Variant;
  resourceType?: ResourceType;
  embedded?: boolean;
  toolbarControl?: ReactNode;
}) {
  const workload = resourceType === 'Deployment' || resourceType === 'Stack' || resourceType === 'SwarmService';
  if (toolbarControl) {
    return (
      <div className="min-w-0 overflow-hidden rounded-lg border [&_[data-slot=table-container]]:rounded-none [&_[data-slot=table-container]]:border-0 [&_[data-slot=table-header]_tr]:bg-sidebar!">
        <ToolbarSkeleton joined control={toolbarControl} />
        <span role="status" className="sr-only">
          Loading resource…
        </span>
        <TableSkeleton />
      </div>
    );
  }
  const Wrapper = embedded ? 'div' : AppContent;
  return (
    <Wrapper role="status" aria-label="Loading resource" className="min-w-0">
      <span className="sr-only">Loading resource…</span>
      <div inert aria-hidden="true" className="flex min-w-0 flex-col gap-(--section-gap)">
        <HeaderSkeleton
          bordered={variant === 'edit' || variant === 'runtime' || variant === 'detail'}
          withDescription={variant !== 'runtime' && variant !== 'detail' && variant !== 'add'}
          withActions={
            variant === 'edit' ||
            variant === 'list' ||
            variant === 'platform' ||
            variant === 'runtime' ||
            variant === 'detail'
          }
          withTags={variant === 'edit'}
          withSummary={variant === 'edit' && workload}
        />
        {variant === 'list' && (
          <div className="overflow-hidden rounded-lg border [&_[data-slot=table-container]]:rounded-none [&_[data-slot=table-container]]:border-0 [&_[data-slot=table-header]_tr]:bg-sidebar!">
            <ToolbarSkeleton joined />
            <TableSkeleton />
          </div>
        )}
        {variant === 'platform' && (
          <>
            <ToolbarSkeleton />
            <PlatformCards />
          </>
        )}
        {(variant === 'detail' || variant === 'runtime') && <FactsSkeleton />}
        {variant === 'edit' && (
          <div className="flex min-w-0 flex-col gap-5">
            <TabsSkeleton />
            <FormSkeleton compactControl={workload} startWithImage={resourceType === 'Deployment'} />
          </div>
        )}
        {(variant === 'runtime' || variant === 'tabbed-form' || variant === 'tabbed-list') && <TabsSkeleton />}
        {(variant === 'profile' || variant === 'license') && <OverviewSkeleton license={variant === 'license'} />}
        {(variant === 'add' || variant === 'tabbed-form') && <FormSkeleton add={variant === 'add'} />}
        {variant === 'tabbed-list' && <TableSkeleton />}
        {(variant === 'detail' || variant === 'page') && <FactsSkeleton />}
        {variant === 'runtime' && (
          <div className="min-h-72 space-y-2.5 rounded-lg border p-(--surface-padding)">
            {[0, 1, 2, 3, 4].map((line) => (
              <Skeleton key={line} className={cn('h-3 max-w-xl', line % 2 === 0 ? 'w-3/4' : 'w-1/2')} />
            ))}
          </div>
        )}
      </div>
    </Wrapper>
  );
}
