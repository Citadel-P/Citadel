import { AppContent } from '@/components/custom/app-content';
import { Skeleton } from '@/components/ui/skeleton';

/** Dashboard-shaped placeholder: header, summary tiles and widgets, shown until the board loads. */
export function DashboardSkeleton() {
  return (
    <AppContent role="status" aria-label="Loading dashboard" className="min-w-0">
      <span className="sr-only">Loading dashboard…</span>
      <div aria-hidden="true" className="flex min-w-0 flex-col gap-(--section-gap)">
        <div className="flex flex-wrap items-center justify-between gap-4 rounded-lg border bg-sidebar p-(--surface-padding)">
          <div className="flex min-w-0 items-center gap-3">
            <Skeleton className="size-11 shrink-0" />
            <div className="space-y-2">
              <Skeleton className="h-6 w-40 sm:w-52" />
              <Skeleton className="h-3 w-32" />
            </div>
          </div>
          <Skeleton className="h-9 w-56" />
        </div>
        <div className="grid grid-cols-2 gap-(--section-gap) rounded-lg border bg-sidebar p-(--surface-padding) xl:grid-cols-4">
          {[0, 1, 2, 3].map((tile) => (
            <div key={tile} className="flex items-center gap-3">
              <Skeleton className="size-9 shrink-0" />
              <div className="space-y-2">
                <Skeleton className="h-3 w-24" />
                <Skeleton className="h-6 w-12" />
              </div>
            </div>
          ))}
        </div>
        <div className="grid gap-(--section-gap) lg:grid-cols-2">
          {[0, 1].map((widget) => (
            <div key={widget} className="space-y-4 rounded-lg border bg-sidebar p-(--surface-padding)">
              <Skeleton className="h-5 w-36" />
              <Skeleton className="h-40 w-full" />
            </div>
          ))}
        </div>
        <div className="space-y-3 rounded-lg border bg-sidebar p-(--surface-padding)">
          <Skeleton className="h-5 w-32" />
          {[0, 1, 2, 3].map((row) => (
            <Skeleton key={row} className="h-6 w-full" />
          ))}
        </div>
      </div>
    </AppContent>
  );
}
