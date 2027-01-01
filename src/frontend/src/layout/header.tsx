import { AlertEventStatus, AlertResourceType, AlertSeverity, type AlertEventView } from '@/api/generated/api.types';
import type { ResourceType } from '@/api/types';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Separator } from '@/components/ui/separator';
import { SidebarTrigger, useSidebar } from '@/components/ui/sidebar';
import { useAuthContext } from '@/features/auth/auth-context';
import { getInitials } from '@/features/profile/utils';
import { newestAlertFirst } from '@/lib/alert-events';
import { useRead } from '@/lib/hooks';
import { useAlertFeed } from '@/lib/context/app-context';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { jwtDecode } from 'jwt-decode';
import { Bell, BellOff, LogOut, User } from 'lucide-react';
import { useMemo } from 'react';
import { useNavigate } from 'react-router';
import { BreadcrumbTrail } from './breadcrumb';
import { GlobalSearch } from '@/features/search/global-search';
import { useOpenAlertEventSheet } from '@/features/alerters/alert-events/alert-task-sheet';
import { CitadelIcons } from '@/lib/icons';
import type { DateTimeFormatter } from '@/lib/date-time';
import { cn, formatActivityEvent } from '@/lib/utils';
import { HeaderFeed, HeaderFeedPreview, headerFeedClass, headerFeedRowClass } from './header-feed';
import { OperationsPanel } from './operations/panel';
import { LiveConnectionIndicator } from './live-connection-indicator';
import { ThemeToggle } from './theme-toggle';
import { quietIconButtonClass } from './quiet-icon-button';
import { resourceColor } from '@/components/custom/category-colors';
import { statusIndicatorClass, statusTextClass } from '@/components/custom/status-tone';

export function Header() {
  const { isMobile } = useSidebar();
  return (
    <header className="flex h-(--layout-header-height) shrink-0 items-center gap-2 border-b border-sidebar-border bg-sidebar px-(--content-padding-x) max-sm:gap-1 max-sm:px-2 max-sm:[--control-height:2.25rem] shadow-none transition-[width,height]">
      {isMobile && (
        <>
          <SidebarTrigger className={quietIconButtonClass} />
          <Separator orientation="vertical" className="mr-2 h-4 max-sm:hidden" />
        </>
      )}
      <div className="flex min-w-0 flex-1 items-center">
        <BreadcrumbTrail compact className="min-w-0" />
      </div>
      <div className="flex shrink-0 items-center px-2 empty:hidden sm:px-4">
        <LiveConnectionIndicator />
      </div>
      <div className="ml-auto flex items-center sm:gap-2">
        <GlobalSearch />
        <OperationsPanel />
        <AlertBell />
        <ThemeToggle className={quietIconButtonClass} />
        <HeaderAccountMenu />
      </div>
    </header>
  );
}

function HeaderAccountMenu() {
  const navigate = useNavigate();
  const { logout, accessToken } = useAuthContext();
  const { data: cachedProfileData } = useRead('getCurrentProfile', undefined, { enabled: false });
  const tokenProfile = useMemo(() => getTokenProfile(accessToken), [accessToken]);
  const profile = cachedProfileData?.data ?? tokenProfile;

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="icon-sm" aria-label="Open account menu">
          <span className="flex size-7 items-center justify-center rounded-md bg-primary/10 text-xs font-semibold text-primary">
            {profile?.displayName ? getInitials(profile.displayName) : <User className="size-4" />}
          </span>
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-72 p-2">
        <DropdownMenuLabel className="px-2 py-2">
          <div className="flex min-w-0 items-center gap-3">
            <div className="flex size-9 shrink-0 items-center justify-center rounded-md bg-primary/10 text-xs font-semibold text-primary">
              {profile?.displayName ? getInitials(profile.displayName) : <User className="size-4" />}
            </div>
            <div className="min-w-0">
              <div className="truncate text-sm font-semibold">{profile?.displayName ?? 'Profile'}</div>
              <div className="truncate text-xs font-normal text-muted-foreground">{profile?.email ?? ''}</div>
            </div>
          </div>
        </DropdownMenuLabel>
        <DropdownMenuItem onClick={() => navigate('/profile')}>
          <User className="size-4" />
          My Profile
        </DropdownMenuItem>
        <DropdownMenuItem variant="destructive" onClick={logout}>
          <LogOut className="size-4" />
          Log out
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function AlertBell() {
  const openAlertSheet = useOpenAlertEventSheet();
  const formatDateTime = useProfileDateTimeFormatter();
  const { unresolvedAlertCount, liveAlertEvents } = useAlertFeed();
  const latestEvents = useMemo(
    () =>
      Object.values(liveAlertEvents)
        .filter((event) => event.status !== AlertEventStatus.Resolved)
        .sort(newestAlertFirst)
        .slice(0, 5),
    [liveAlertEvents],
  );
  const badge = unresolvedAlertCount > 99 ? '99+' : unresolvedAlertCount.toString();

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label={
            unresolvedAlertCount > 0 ? `Open alert notifications, ${badge} unresolved` : 'Open alert notifications'
          }
          className={cn('relative', quietIconButtonClass)}>
          <Bell className="size-4" />
          {unresolvedAlertCount > 0 ? (
            <span className="absolute -right-1 -top-1 min-w-4 rounded-full bg-destructive px-1 text-3xs font-semibold leading-4 text-destructive-foreground">
              {badge}
            </span>
          ) : null}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" collisionPadding={8} className={headerFeedClass}>
        <HeaderFeed
          menu
          title="Alerts"
          subtitle="Recent unresolved events"
          counts={unresolvedAlertCount > 0 ? [unresolvedAlertCount + ' unresolved'] : []}
          empty={{
            icon: BellOff,
            title: 'No unresolved alerts',
            description: 'New operational alerts will appear here.',
          }}
          to="/alerts">
          {latestEvents.length
            ? latestEvents.map((event) => (
                <AlertEventPreview
                  key={event.id}
                  event={event}
                  formatDateTime={formatDateTime}
                  onOpen={() => openAlertSheet(event.id)}
                />
              ))
            : null}
        </HeaderFeed>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function AlertEventPreview({
  event,
  formatDateTime,
  onOpen,
}: {
  event: AlertEventView;
  formatDateTime: DateTimeFormatter;
  onOpen: () => void;
}) {
  const Icon = CitadelIcons[event.resourceType as ResourceType] ?? CitadelIcons.Alert;
  const resourceIconClassName = alertResourceIconStyles[event.resourceType] ?? 'bg-muted/60 text-muted-foreground';
  const severityStyle = alertSeverityStyles[event.severity] ?? alertSeverityStyles[AlertSeverity.Info];

  return (
    <DropdownMenuItem onSelect={onOpen} className={cn(headerFeedRowClass, 'cursor-pointer focus:bg-accent/60')}>
      <HeaderFeedPreview
        icon={Icon}
        iconClassName={resourceIconClassName}
        title={formatActivityEvent(event.type)}
        time={<span title={formatDateTime(event.createdAt, 'exact')}>{formatDateTime(event.createdAt)}</span>}
        message={event.message}>
        <span className={cn('inline-flex shrink-0 items-center gap-1.5 font-medium', severityStyle.text)}>
          <span className={cn('size-1.5 rounded-full', severityStyle.dot)} />
          {event.severity}
        </span>
        <span className="size-0.5 shrink-0 rounded-full bg-border" />
        <span className="truncate text-muted-foreground">
          {event.resourceName || formatActivityEvent(event.resourceType)}
        </span>
        {event.status === AlertEventStatus.Acknowledged ? (
          <>
            <span className="size-0.5 shrink-0 rounded-full bg-border" />
            <span className="shrink-0 text-muted-foreground">Acknowledged</span>
          </>
        ) : null}
      </HeaderFeedPreview>
    </DropdownMenuItem>
  );
}

const alertResourceIconStyles: Record<AlertResourceType, string> = {
  [AlertResourceType.Platform]: resourceColor('platforms').chip,
  [AlertResourceType.Deployment]: resourceColor('deployments').chip,
  [AlertResourceType.SwarmService]: resourceColor('services').chip,
  [AlertResourceType.Workflow]: resourceColor('scripts').chip,
  [AlertResourceType.Stack]: resourceColor('stacks').chip,
  [AlertResourceType.GitRepository]: resourceColor('gitRepositories').chip,
  [AlertResourceType.Webhook]: resourceColor('webhooks').chip,
  [AlertResourceType.Script]: resourceColor('scripts').chip,
  [AlertResourceType.BackupPolicy]: resourceColor('backups').chip,
  [AlertResourceType.Build]: resourceColor('builds').chip,
  [AlertResourceType.BuildAgentPool]: resourceColor('builds').chip,
  [AlertResourceType.License]: resourceColor('license').chip,
  [AlertResourceType.Updates]: resourceColor('updates').chip,
};

const alertSeverityStyles: Record<AlertSeverity, { dot: string; text: string }> = {
  [AlertSeverity.Info]: { dot: statusIndicatorClass.info, text: statusTextClass.info },
  [AlertSeverity.Warning]: { dot: statusIndicatorClass.warning, text: statusTextClass.warning },
  [AlertSeverity.Critical]: { dot: statusIndicatorClass.danger, text: statusTextClass.danger },
};

function getTokenProfile(accessToken: string | undefined) {
  if (!accessToken) return undefined;

  try {
    const decoded = jwtDecode<{ displayName?: string; name?: string; email?: string }>(accessToken);
    return {
      displayName: decoded.displayName ?? decoded.name,
      email: decoded.email,
    };
  } catch {
    return undefined;
  }
}
