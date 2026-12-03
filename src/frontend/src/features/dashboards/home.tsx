import { Link } from 'react-router';
import { AppContent } from '@/components/custom/app-content';
import { PageTitle } from '@/features/tags/components';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { Surface } from '@/components/custom/surface';
import { Button } from '@/components/ui/button';
import { useRead } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';
import { SavedDashboard } from './board';
import { DashboardSkeleton } from './skeleton';

export default function DashboardHome() {
  const home = useRead('getDashboardDefault', undefined, { staleTime: 0, refetchOnMount: 'always' });
  if (home.isError)
    return <ResourceReadError page error={home.error} refetch={home.refetch} isFetching={home.isFetching} />;
  if (!home.isFetchedAfterMount || !home.data) return <DashboardSkeleton />;
  const id = home.data.data.dashboardId;
  if (id) return <SavedDashboard key={id} id={id} />;
  return (
    <AppContent>
      <Surface className="flex flex-col items-center gap-3 bg-sidebar py-12 text-center text-foreground shadow-none">
        <CitadelIcons.Dashboard aria-hidden="true" className="size-6 text-muted-foreground" />
        <PageTitle>Choose a home dashboard</PageTitle>
        <p className="text-sm text-muted-foreground">Open a dashboard and select Set as home.</p>
        <Button asChild variant="outline">
          <Link to="/dashboards">Browse dashboards</Link>
        </Button>
      </Surface>
    </AppContent>
  );
}
