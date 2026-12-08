import { Info, PanelLeft } from 'lucide-react';
import LogoIcon from '@/assets/logo.svg?react';
import { SidebarMenu } from './sidebar-menu';
import { SidebarUtilities } from './sidebar-utilities';
import { Link } from 'react-router';
import { useRead } from '@/lib/hooks';
import { cn } from '@/lib/utils';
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
  const { state, isMobile, toggleSidebar } = useSidebar();
  const sidebarMinimized = state === 'collapsed' && !isMobile;
  const { applicationInfo } = useAppContext();
  const { data: profileResponse } = useRead('getCurrentProfile');
  const { entitlements } = useLicenseEntitlements();
  const version = applicationInfo?.version ?? '-';
  const licenseType = entitlements?.effectiveEdition ?? '-';
  const isAdministrator = profileResponse?.data?.authorization.isAdministrator === true;

  return (
    <SidebarRoot collapsible="icon">
      <SidebarHeader className="h-16 justify-center border-b border-sidebar-border">
        {sidebarMinimized ? (
          <button
            type="button"
            aria-label="Expand sidebar"
            title="Expand sidebar"
            onClick={toggleSidebar}
            className="group/expand relative flex size-8 items-center justify-center rounded-md outline-hidden transition-colors hover:bg-foreground/[0.04] focus-visible:ring-2 focus-visible:ring-sidebar-ring/50 dark:hover:bg-foreground/[0.06]">
            <LogoIcon
              className="size-8 transition-opacity group-hover/expand:opacity-0 group-focus-visible/expand:opacity-0"
              aria-hidden="true"
            />
            <PanelLeft
              className="absolute size-4 stroke-[1.5] text-foreground opacity-0 transition-opacity group-hover/expand:opacity-100 group-focus-visible/expand:opacity-100"
              aria-hidden="true"
            />
          </button>
        ) : (
          <div className="flex min-w-0 items-center gap-2">
            <Link
              to="/"
              aria-label="Citadel home"
              className="flex h-10 min-w-0 flex-1 cursor-pointer items-center gap-2.5 rounded-md focus:outline-hidden focus-visible:ring-2 focus-visible:ring-sidebar-ring/50">
              <span className="flex size-8 shrink-0 items-center justify-center">
                <LogoIcon className="size-8" />
              </span>
              <b className="truncate text-sm font-semibold text-foreground">Citadel</b>
            </Link>
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label={isMobile ? 'Close sidebar' : 'Collapse sidebar'}
              title={isMobile ? 'Close sidebar' : 'Collapse sidebar'}
              onClick={toggleSidebar}
              className={cn('shrink-0', quietIconButtonClass)}>
              <PanelLeft className="size-4" aria-hidden="true" />
            </Button>
          </div>
        )}
      </SidebarHeader>

      <SidebarContent className="sidebar-scroll-area">
        <SidebarMenu />
      </SidebarContent>

      <SidebarUtilities />

      <SidebarFooter className={cn('shrink-0 justify-center py-1', sidebarMinimized ? 'h-10' : 'h-9 px-4')}>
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
          <div className="flex min-w-0 items-center justify-between gap-2 rounded-md px-2 py-1 text-2xs text-muted-foreground">
            <a
              target="_blank"
              rel="noreferrer"
              href="https://github.com/Citadel-P/Citadel"
              title={`v ${version}`}
              className="min-w-0 max-w-[16ch] truncate hover:text-foreground hover:underline">
              v {version}
            </a>
            {isAdministrator ? (
              <Link to="/license" className="shrink-0 whitespace-nowrap hover:text-foreground">
                {licenseType}
              </Link>
            ) : (
              <span className="shrink-0 whitespace-nowrap hover:text-foreground">{licenseType}</span>
            )}
          </div>
        )}
      </SidebarFooter>
      <SidebarRail />
    </SidebarRoot>
  );
};
