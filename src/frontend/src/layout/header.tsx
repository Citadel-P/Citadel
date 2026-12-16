import { AlertEventStatus, AlertResourceType, AlertSeverity, type AlertEventView } from '@/api/generated/api.types';
import type { ResourceType } from '@/api/types';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Separator } from '@/components/ui/separator';
import { SidebarTrigger, useSidebar } from '@/components/ui/sidebar';
import { useAuthContext } from '@/features/auth/auth-context';
import { getInitials } from '@/features/profile/utils';
import { useRead } from '@/lib/hooks';
import { useAppContext } from '@/lib/context/app-context';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { jwtDecode } from 'jwt-decode';
import { ArrowRight, Bell, BellOff, LogOut, User } from 'lucide-react';
import { useMemo } from 'react';
import { useNavigate } from 'react-router';
import { BreadcrumbTrail } from './breadcrumb';
import { GlobalSearch } from '@/features/search/global-search';
import { useOpenAlertEventSheet } from '@/features/alerters/alert-events/alert-task-sheet';
import { CitadelIcons } from '@/lib/icons';
import type { DateTimeFormatter } from '@/lib/date-time';
import { cn, formatActivityEvent } from '@/lib/utils';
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
  const navigate = useNavigate();
  const openAlertSheet = useOpenAlertEventSheet();
  const formatDateTime = useProfileDateTimeFormatter();
  const { unresolvedAlertCount, liveAlertEvents } = useAppContext();
  const latestEvents = useMemo(
    () =>
      Object.values(liveAlertEvents)
        .filter((event) => event.status !== AlertEventStatus.Resolved)
        .sort((a, b) => new Date(b.createdAt).getTime() - new Date(a.createdAt).getTime())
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
      <DropdownMenuContent align="end" className="w-96 max-w-[calc(100vw-1rem)] overflow-hidden p-0">
        <DropdownMenuLabel className="flex items-center justify-between gap-3 px-4 py-3">
          <span className="min-w-0">
            <span className="block text-sm font-semibold">Alerts</span>
            <span className="block text-xs font-normal text-muted-foreground">Recent unresolved events</span>
          </span>
          {unresolvedAlertCount > 0 ? (
            <span className="shrink-0 rounded-full border bg-muted/50 px-2 py-0.5 text-2xs font-medium tabular-nums text-muted-foreground">
              {unresolvedAlertCount} unresolved
            </span>
          ) : null}
        </DropdownMenuLabel>
        <DropdownMenuSeparator className="m-0" />
        {latestEvents.length > 0 ? (
          <div className="max-h-96 divide-y divide-border/60 overflow-y-auto">
            {latestEvents.map((event) => (
              <AlertEventPreview
                key={event.id}
                event={event}
                formatDateTime={formatDateTime}
                onOpen={() => openAlertSheet(event.id)}
              />
            ))}
          </div>
        ) : (
          <div className="flex flex-col items-center px-6 py-8 text-center">
            <span className="mb-3 flex size-9 items-center justify-center rounded-full border bg-muted/40 text-muted-foreground">
              <BellOff className="size-4" />
            </span>
            <span className="text-sm font-medium">No unresolved alerts</span>
            <span className="mt-1 text-xs text-muted-foreground">New operational alerts will appear here.</span>
          </div>
        )}
        <DropdownMenuSeparator className="m-0" />
        <DropdownMenuItem
          onClick={() => navigate('/alerts')}
          className="h-10 justify-between rounded-none px-4 text-xs font-medium">
          <span>View all alerts</span>
          <ArrowRight className="size-3.5" />
        </DropdownMenuItem>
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
    <DropdownMenuItem
      onSelect={onOpen}
      className="h-auto cursor-pointer items-center gap-3 rounded-none px-4 py-3 focus:bg-accent/60">
      <span className={cn('flex size-7 shrink-0 items-center justify-center rounded-full', resourceIconClassName)}>
        <Icon className="size-3.5" />
      </span>

      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-2">
          <span className="truncate text-sm font-medium text-foreground">{formatActivityEvent(event.type)}</span>
          <span
            className="ml-auto shrink-0 text-2xs font-normal text-muted-foreground"
            title={formatDateTime(event.createdAt, 'exact')}>
            {formatDateTime(event.createdAt)}
          </span>
        </div>

        <p className="mt-1 line-clamp-2 text-xs font-normal leading-4 text-muted-foreground">{event.message}</p>

        <div className="mt-2 flex min-w-0 items-center gap-1.5 text-2xs font-normal">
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
        </div>
      </div>
    </DropdownMenuItem>
  );
}

const alertResourceIconStyles: Record<AlertResourceType, string> = {
  [AlertResourceType.Platform]: resourceColor('platforms').chip,
  [AlertResourceType.Deployment]: resourceColor('deployments').chip,
  [AlertResourceType.SwarmService]: resourceColor('services').chip,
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
