import { useEffect } from 'react';
import { ArrowUpRight, Info, PanelLeft, X } from 'lucide-react';
import LogoIcon from '@/assets/logo.svg?react';
import { SidebarMenu } from './sidebar-menu';
import { SidebarUtilities } from './sidebar-utilities';
import { Link, useLocation } from 'react-router';
import { useRead } from '@/lib/hooks';
import { cn } from '@/lib/utils';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { quietIconButtonClass } from '../quiet-icon-button';
import { useAppContext } from '@/lib/context/app-context';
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

  const ToggleIcon = isMobile ? X : PanelLeft;
  const sidebarMinimized = state === 'collapsed' && !isMobile;
  const { applicationInfo } = useAppContext();
  const { data: profileResponse } = useRead('getCurrentProfile');
  const { entitlements } = useLicenseEntitlements();
  const version = applicationInfo?.version ?? '-';
  const licenseType = entitlements?.effectiveEdition ?? '-';
  const isAdministrator = profileResponse?.data?.authorization.isAdministrator === true;

  return (
    <SidebarRoot collapsible="icon">
      <SidebarHeader className="h-(--layout-header-height) shrink-0 justify-center border-b border-sidebar-border px-4 group-data-[collapsible=icon]:items-center group-data-[collapsible=icon]:px-0">
        {sidebarMinimized ? (
          <button
            type="button"
            aria-label="Expand sidebar"
            title="Expand sidebar"
            onClick={toggleSidebar}
            className="group/expand relative flex size-8 items-center justify-center rounded-md outline-hidden transition-colors motion-reduce:transition-none hover:bg-sidebar-accent focus-visible:ring-2 focus-visible:ring-sidebar-ring">
            <LogoIcon
              className="size-8 transition-opacity motion-reduce:transition-none group-hover/expand:opacity-0 group-focus-visible/expand:opacity-0"
              aria-hidden="true"
            />
            <PanelLeft
              className="absolute size-4 text-sidebar-foreground opacity-0 transition-opacity motion-reduce:transition-none group-hover/expand:opacity-100 group-focus-visible/expand:opacity-100"
              aria-hidden="true"
            />
          </button>
        ) : (
          <div className="flex min-w-0 items-center gap-2">
            <Link
              to="/"
              aria-label="Citadel home"
              className="flex h-10 min-w-0 flex-1 cursor-pointer items-center gap-2 rounded-md focus:outline-hidden focus-visible:ring-2 focus-visible:ring-sidebar-ring">
              <span className="flex size-8 shrink-0 items-center justify-center">
                <LogoIcon className="size-8" />
              </span>
              <b className="truncate text-lg font-semibold tracking-tight text-sidebar-foreground">Citadel</b>
            </Link>
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label={isMobile ? 'Close sidebar' : 'Collapse sidebar'}
              title={isMobile ? 'Close sidebar' : 'Collapse sidebar'}
              onClick={toggleSidebar}
              className={cn(
                quietIconButtonClass,
                'focus-visible:border-sidebar-ring focus-visible:ring-sidebar-ring/50',
              )}>
              <ToggleIcon className="size-4.5" aria-hidden="true" />
            </Button>
          </div>
        )}
      </SidebarHeader>

      <SidebarContent role="navigation" aria-label="Main" className="sidebar-scroll-area scroll-pt-2 scroll-pb-4">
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
              <ArrowUpRight className="size-3 shrink-0" aria-hidden="true" />
            </a>
            <Badge
              variant="outline"
              asChild={isAdministrator}
              className="text-2xs text-sidebar-foreground/75 focus-visible:border-sidebar-ring focus-visible:ring-sidebar-ring/50">
              {isAdministrator ? <Link to="/license">{licenseType}</Link> : licenseType}
            </Badge>
          </div>
        )}
      </SidebarFooter>
      {!isMobile && <SidebarRail />}
    </SidebarRoot>
  );
};
