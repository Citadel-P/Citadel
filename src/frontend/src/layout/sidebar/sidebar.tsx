import { useEffect } from 'react';
import { ArrowLeftToLine, ArrowRightFromLine, Info, X } from 'lucide-react';
import LogoIcon from '@/assets/logo.svg?react';
import { SidebarMenu } from './sidebar-menu';
import { SidebarUtilities } from './sidebar-utilities';
import { Link, useLocation } from 'react-router';
import { useRead } from '@/lib/hooks';
import { cn } from '@/lib/utils';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { quietIconButtonClass } from '../quiet-icon-button';
import { useApplicationInfo } from '@/lib/context/app-context';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import {
  Sidebar as SidebarRoot,
  SidebarContent,
  SidebarFooter,
  SidebarHeader,
  SidebarRail,
  SidebarMenuButton,
  useSidebar,
} from '@/components/ui/sidebar';

export const Sidebar = () => {
  const { state, isMobile, toggleSidebar, setOpenMobile } = useSidebar();
  const { key: locationKey } = useLocation();
  useEffect(() => {
    setOpenMobile(false);
  }, [locationKey, setOpenMobile]);

  const sidebarMinimized = state === 'collapsed' && !isMobile;
  const ToggleIcon = isMobile ? X : sidebarMinimized ? ArrowRightFromLine : ArrowLeftToLine;
  const applicationInfo = useApplicationInfo();
  const { data: profileResponse } = useRead('getCurrentProfile');
  const { entitlements } = useLicenseEntitlements();
  const version = applicationInfo?.version ?? '-';
  const licenseType = entitlements?.effectiveEdition ?? '-';
  const isAdministrator = profileResponse?.data?.authorization.isAdministrator === true;

  return (
    <SidebarRoot collapsible="icon">
      <SidebarHeader className="group/header h-(--layout-header-height) shrink-0 flex-row items-center justify-center gap-2 border-b border-sidebar-border px-4 group-data-[collapsible=icon]:px-0">
        {!sidebarMinimized && (
          <Link
            to="/"
            aria-label="Citadel home"
            className="flex h-10 min-w-0 flex-1 cursor-pointer items-center gap-2 rounded-md focus:outline-hidden focus-visible:ring-2 focus-visible:ring-sidebar-ring">
            <LogoIcon className="size-7 shrink-0" />
            <b className="truncate text-base font-semibold tracking-tight text-sidebar-foreground">Citadel</b>
          </Link>
        )}
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label={isMobile ? 'Close sidebar' : sidebarMinimized ? 'Expand sidebar' : 'Collapse sidebar'}
          aria-expanded={isMobile ? undefined : !sidebarMinimized}
          onClick={toggleSidebar}
          className={cn(
            quietIconButtonClass,
            'group/toggle relative cursor-pointer focus-visible:border-sidebar-ring focus-visible:ring-sidebar-ring/50 motion-reduce:transition-none',
            !isMobile &&
              !sidebarMinimized &&
              '[@media(hover:hover)]:opacity-0 group-hover/header:opacity-100 focus-visible:opacity-100',
          )}>
          {sidebarMinimized && (
            <LogoIcon
              aria-hidden="true"
              className="size-7 group-hover/toggle:opacity-0 group-focus-visible/toggle:opacity-0 motion-safe:transition-opacity"
            />
          )}
          <ToggleIcon
            aria-hidden="true"
            className={cn(
              'size-4.5',
              sidebarMinimized &&
                'absolute opacity-0 group-hover/toggle:opacity-100 group-focus-visible/toggle:opacity-100 motion-safe:transition-opacity',
            )}
          />
        </Button>
      </SidebarHeader>

      <SidebarContent
        role="navigation"
        aria-label="Main"
        className="sidebar-scroll-area relative scroll-pt-2 scroll-pb-4">
        <SidebarMenu />
      </SidebarContent>

      <SidebarUtilities />

      <SidebarFooter className={cn('shrink-0 justify-center py-0', sidebarMinimized ? 'h-12 px-0' : 'h-10 px-6')}>
        {sidebarMinimized ? (
          <SidebarMenuButton asChild tooltip={`Version ${version} · ${licenseType}`}>
            <a
              href="https://github.com/Citadel-P/Citadel"
              target="_blank"
              rel="noreferrer"
              aria-label={`Citadel version ${version}, ${licenseType} edition`}>
              <Info className="size-3.5 text-muted-foreground" aria-hidden="true" />
            </a>
          </SidebarMenuButton>
        ) : (
          <div className="flex min-w-0 items-center justify-between gap-2 text-xs text-sidebar-foreground/70">
            <a
              target="_blank"
              rel="noreferrer"
              href="https://github.com/Citadel-P/Citadel"
              title={`Citadel v${version} on GitHub`}
              className="flex min-w-0 items-center gap-1 rounded-sm hover:text-sidebar-foreground focus-visible:ring-2 focus-visible:ring-sidebar-ring">
              <span className="truncate tabular-nums">v{version}</span>
            </a>
            <Badge
              variant="outline"
              asChild={isAdministrator}
              className="border-transparent text-2xs text-sidebar-foreground/75 focus-visible:border-sidebar-ring focus-visible:ring-sidebar-ring/50">
              {isAdministrator ? <Link to="/license">{licenseType}</Link> : licenseType}
            </Badge>
          </div>
        )}
      </SidebarFooter>
      {!isMobile && <SidebarRail />}
    </SidebarRoot>
  );
};
