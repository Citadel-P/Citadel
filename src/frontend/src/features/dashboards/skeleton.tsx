import { AppContent } from '@/components/custom/app-content';
import { ResourceDetailHeader } from '@/components/custom/resource-detail-header';
import { Skeleton } from '@/components/ui/skeleton';

export function DashboardSkeleton() {
  return (
    <AppContent role="status" aria-label="Loading dashboard" className="min-w-0">
      <span className="sr-only">Loading dashboard…</span>
      <div inert aria-hidden="true" className="flex min-w-0 flex-col gap-(--section-gap)">
        <ResourceDetailHeader
          icon={<Skeleton className="size-5 bg-primary/15" />}
          tags={
            <div className="flex flex-wrap gap-2">
              <Skeleton className="h-(--control-height) w-24" />
              <Skeleton className="h-(--control-height) w-28" />
            </div>
          }
          actions={<Skeleton className="h-(--control-height) w-48 max-w-full" />}>
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <Skeleton className="h-6 w-40 max-w-full sm:w-52" />
            <Skeleton className="h-5 w-24" />
          </div>
        </ResourceDetailHeader>
        <div className="grid grid-cols-2 overflow-hidden rounded-lg border lg:grid-cols-4">
          {[0, 1, 2, 3].map((tile) => (
            <div
              key={tile}
              className="flex min-w-0 items-center gap-3 p-(--surface-padding) lg:border-r lg:last:border-r-0">
              <Skeleton className="size-9 shrink-0" />
              <div className="min-w-0 space-y-2">
                <Skeleton className="h-3 w-24 max-w-full" />
                {tile > 0 && <Skeleton className="h-6 w-12 max-w-full" />}
              </div>
            </div>
          ))}
        </div>
        <div className="grid gap-(--section-gap) lg:grid-cols-[minmax(0,7fr)_minmax(0,5fr)]">
          <div className="min-h-56 rounded-lg border lg:min-h-64">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b px-(--surface-padding) py-3">
              <Skeleton className="h-5 w-36" />
              <Skeleton className="h-6 w-32" />
            </div>
            <div className="flex flex-col items-center gap-3 p-(--surface-padding) pt-8">
              <Skeleton className="size-12 rounded-full" />
              <Skeleton className="h-4 w-48 max-w-full" />
            </div>
          </div>
          <div className="min-h-56 space-y-4 rounded-lg border p-(--surface-padding) lg:min-h-64">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <Skeleton className="h-5 w-32" />
              <Skeleton className="h-(--control-height) w-28" />
            </div>
            <Skeleton className="mx-auto size-28 rounded-full" />
          </div>
        </div>
        <div className="overflow-hidden rounded-lg border">
          <div className="border-b px-(--surface-padding) py-3">
            <Skeleton className="h-5 w-32" />
          </div>
          <div className="space-y-3 p-(--surface-padding)">
            {[0, 1, 2].map((row) => (
              <div key={row} className="flex items-center gap-2">
                <Skeleton className="size-5 shrink-0 rounded-full" />
                <Skeleton className="h-3 w-48 max-w-full" />
                <Skeleton className="ml-auto h-3 w-20 shrink-0" />
              </div>
            ))}
          </div>
          <div className="flex justify-center border-t px-(--surface-padding) py-3">
            <Skeleton className="h-3 w-32" />
          </div>
        </div>
      </div>
    </AppContent>
  );
}
