import { Fragment } from 'react';
import { ISubMenuItem, MenuItems } from './menu-items';
import { Link, useLocation } from 'react-router';
import { useAppContext } from '@/lib/context/app-context';
import { statusIndicatorClass } from '@/components/custom/status-tone';
import { cn } from '@/lib/utils';
import {
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarMenu as SidebarMenuList,
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
  useSidebar,
} from '@/components/ui/sidebar';
import { isSidebarRouteActive } from './sidebar-routes';
import { SidebarActiveIndicator } from './sidebar-active-indicator';

export const SidebarMenu = () => {
  const { pathname } = useLocation();
  const { unresolvedAlertCount } = useAppContext();
  const { state, isMobile } = useSidebar();
  const sidebarMinimized = state === 'collapsed' && !isMobile;
  const activeRoute = MenuItems.flatMap((menu) => menu.items).find((item) =>
    isSidebarRouteActive(pathname, item.route),
  )?.route;
  return (
    <>
      <SidebarActiveIndicator activeKey={activeRoute} />
      {MenuItems.map((menu) => (
        <Fragment key={menu.group}>
          {/* Let section gaps shrink before the menu needs to scroll. */}
          {menu.group && (
            <div aria-hidden="true" className="flex basis-3 items-center justify-center">
              {sidebarMinimized && <span className="h-px w-5 bg-sidebar-border" />}
            </div>
          )}
          <SidebarGroup className="shrink-0 px-1 py-0">
            {menu.group && <SidebarGroupLabel className="h-5 items-end px-3 pb-1">{menu.group}</SidebarGroupLabel>}
            <SidebarGroupContent>
              <SidebarMenuList>
                {menu.items.map((item) => (
                  <SidebarMenuItem key={item.route ?? item.label}>
                    <SidebarRow
                      item={{ ...item, active: isSidebarRouteActive(pathname, item.route) }}
                      minimized={sidebarMinimized}
                      badgeCount={item.route === '/alerts' ? unresolvedAlertCount : undefined}
                    />
                  </SidebarMenuItem>
                ))}
              </SidebarMenuList>
            </SidebarGroupContent>
          </SidebarGroup>
        </Fragment>
      ))}
    </>
  );
};

function SidebarRow({ item, minimized, badgeCount }: { item: ISubMenuItem; minimized: boolean; badgeCount?: number }) {
  const hasBadge = !!badgeCount;
  const description = hasBadge ? `${badgeCount} unresolved` : undefined;
  const badgeLabel = badgeCount && badgeCount > 99 ? '99+' : badgeCount?.toString();
  const icon = (
    <span data-sidebar-icon className="relative flex size-4 shrink-0 items-center justify-center [&>svg]:size-3.75">
      {item.icon}
      {hasBadge && minimized && (
        <span
          className={cn(
            'absolute -right-1 -top-1 size-2 rounded-full ring-2 ring-sidebar',
            statusIndicatorClass.danger,
          )}
        />
      )}
    </span>
  );

  return (
    <>
      <SidebarMenuButton
        asChild
        tooltip={description ? `${item.label} · ${description}` : item.label}
        isActive={item.active}
        className={cn(
          hasBadge && !minimized && 'pr-12',
          // The shared indicator draws the active surface so it can slide between rows.
          item.active && 'bg-transparent shadow-none dark:bg-transparent dark:shadow-none',
        )}>
        <Link
          to={item.route ?? '/'}
          aria-label={item.label}
          aria-description={description}
          aria-current={item.active ? 'page' : undefined}>
          {icon}
          <span data-sidebar-label className="truncate">
            {item.label}
          </span>
        </Link>
      </SidebarMenuButton>
      {hasBadge && !minimized && (
        <SidebarMenuBadge
          aria-hidden="true"
          className="bg-status-danger-subtle text-2xs font-medium text-status-danger-foreground">
          {badgeLabel}
        </SidebarMenuBadge>
      )}
    </>
  );
}
