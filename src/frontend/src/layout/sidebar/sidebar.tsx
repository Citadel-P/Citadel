import { UpdateDetails, useAvailableUpdate } from '../update-notice';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { Info } from 'lucide-react';
import LogoIcon from '@/assets/logo.svg?react';
import { SidebarMenu } from './sidebar-menu';
import { SidebarUtilities } from './sidebar-utilities';
import { Link } from 'react-router';
import { useRead } from '@/lib/hooks';
import { cn } from '@/lib/utils';
import { useAppContext } from '@/lib/context/app-context';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import {
  Sidebar as SidebarRoot,
  SidebarContent,
  SidebarFooter,
  SidebarHeader,
  SidebarRail,
  SidebarSeparator,
  SidebarMenuButton,
  useSidebar,
} from '@/components/ui/sidebar';

export const Sidebar = () => {
  const { state, isMobile } = useSidebar();
  const sidebarMinimized = state === 'collapsed' && !isMobile;
  const { applicationInfo } = useAppContext();
  const { data: profileResponse } = useRead('getCurrentProfile');
  const { entitlements } = useLicenseEntitlements();
  const update = useAvailableUpdate();
  const version = applicationInfo?.version ?? '-';
  const licenseType = entitlements?.effectiveEdition ?? '-';
  const isAdministrator = profileResponse?.data?.authorization.isAdministrator === true;

  return (
    <SidebarRoot collapsible="icon">
      <SidebarHeader className="h-16 justify-center border-b border-sidebar-border">
        <Link
          to="/"
          aria-label="Citadel home"
          className="flex h-10 cursor-pointer items-center gap-2.5 rounded-md focus:outline-hidden focus-visible:ring-2 focus-visible:ring-sidebar-ring/50">
          <span className="flex size-8 shrink-0 items-center justify-center">
            <LogoIcon className="size-8" />
          </span>
          <b className="truncate text-sm font-semibold text-foreground group-data-[collapsible=icon]:hidden">Citadel</b>
        </Link>
      </SidebarHeader>

      <SidebarContent className="sidebar-scroll-area">
        <SidebarMenu />
      </SidebarContent>

      <SidebarUtilities />

      <SidebarSeparator />
      <SidebarFooter className={cn('h-10 shrink-0 justify-center py-1', !sidebarMinimized && 'px-4')}>
        {sidebarMinimized && update ? (
          <UpdateDetails update={update}>
            <SidebarMenuButton
              tooltip={`Citadel ${update.version} available`}
              aria-label={`Citadel ${update.version} available`}
              className="relative">
              <Info className="size-3.5 text-muted-foreground" aria-hidden="true" />
              <span className="absolute right-1 top-1 size-1.5 rounded-full bg-primary" aria-hidden="true" />
            </SidebarMenuButton>
          </UpdateDetails>
        ) : sidebarMinimized ? (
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
          <div className="flex min-w-0 items-center justify-between gap-2 rounded-md px-2 py-1 text-xs text-muted-foreground">
            {update ? (
              <Tooltip>
                <TooltipTrigger asChild>
                  <Link
                    to="/updates"
                    aria-label={`Citadel ${update.version} available`}
                    className="flex min-w-0 items-center gap-1.5 rounded-sm hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring">
                    <span className="max-w-[16ch] truncate">v {version}</span>
                    <span className="size-1.5 shrink-0 rounded-full bg-primary" aria-hidden="true" />
                  </Link>
                </TooltipTrigger>
                <TooltipContent>Citadel {update.version} available</TooltipContent>
              </Tooltip>
            ) : (
              <a
                target="_blank"
                rel="noreferrer"
                href="https://github.com/Citadel-P/Citadel"
                title={`v ${version}`}
                className="min-w-0 max-w-[16ch] truncate hover:text-foreground hover:underline">
                v {version}
              </a>
            )}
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
