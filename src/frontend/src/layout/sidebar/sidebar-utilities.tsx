import { Check, ChevronRight } from 'lucide-react';
import { Link, useLocation } from 'react-router';
import { useRead } from '@/lib/hooks';
import { cn } from '@/lib/utils';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { SidebarGroup, SidebarMenu, SidebarMenuButton, SidebarMenuItem, useSidebar } from '@/components/ui/sidebar';
import { UtilityItems, type ISubMenuItem } from './menu-items';
import { isSidebarRouteActive } from './sidebar-routes';
import { useAvailableUpdate } from '../update-notice';

const updateDotClassName = 'size-1.5 shrink-0 rounded-full bg-sidebar-foreground';

export function SidebarUtilities() {
  const { pathname } = useLocation();
  const { isMobile, setOpenMobile } = useSidebar();
  const { data } = useRead('getCurrentProfile');
  const authorization = data?.data?.authorization;
  const update = useAvailableUpdate();
  const updateLabel = update && `Citadel ${update.version} available`;
  const canDisplay = (item: ISubMenuItem) => {
    switch (item.access) {
      case 'administrator':
        return authorization?.isAdministrator === true;
      case 'alertRules':
        return authorization?.alertRules?.canRead === true;
      case 'bindings':
        return authorization?.bindings?.canRead === true;
      case 'tags':
        return authorization?.tags?.canRead === true;
      default:
        return true;
    }
  };
  const menus = UtilityItems.filter(canDisplay)
    .map((item) => ({ ...item, children: item.children?.filter(canDisplay) ?? [] }))
    .filter((item) => item.children.length > 0);

  if (!menus.length) return null;

  return (
    <SidebarGroup className="shrink-0 border-t border-sidebar-border px-3 py-2" aria-label="Utilities">
      <SidebarMenu>
        {menus.map((menu) => {
          const active = menu.children.some((item) => isSidebarRouteActive(pathname, item.route));
          const flagged = Boolean(updateLabel) && menu.children.some((item) => item.route === '/updates');
          const menuLabel = flagged ? `${menu.label}, ${updateLabel}` : menu.label;
          return (
            <SidebarMenuItem key={menu.label}>
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <SidebarMenuButton aria-label={menuLabel} tooltip={menuLabel} isActive={active}>
                    <span
                      data-sidebar-icon
                      className="flex size-4 shrink-0 items-center justify-center [&>svg]:size-3.75">
                      {menu.icon}
                    </span>
                    <span data-sidebar-label className="flex-1 truncate">
                      {menu.label}
                    </span>
                    {flagged && (
                      <span
                        className={cn(
                          updateDotClassName,
                          'group-data-[collapsible=icon]:absolute group-data-[collapsible=icon]:right-1 group-data-[collapsible=icon]:top-1',
                        )}
                        aria-hidden="true"
                      />
                    )}
                    <ChevronRight
                      className={cn(
                        'size-3.5 text-muted-foreground group-data-[collapsible=icon]:hidden',
                        isMobile && '-rotate-90',
                      )}
                      aria-hidden="true"
                    />
                  </SidebarMenuButton>
                </DropdownMenuTrigger>
                <DropdownMenuContent
                  side={isMobile ? 'top' : 'right'}
                  align="end"
                  sideOffset={8}
                  collisionPadding={12}
                  className="grid w-56 max-w-[calc(100vw-2rem)] gap-1">
                  {menu.children.map((item) => {
                    const selected = isSidebarRouteActive(pathname, item.route);
                    return (
                      <DropdownMenuItem
                        key={item.route}
                        asChild
                        className={cn(selected && 'bg-accent font-medium text-accent-foreground')}
                        onSelect={() => {
                          if (isMobile) setOpenMobile(false);
                        }}>
                        <Link to={item.route!} aria-current={selected ? 'page' : undefined}>
                          {item.icon}
                          <span className="flex-1">{item.label}</span>
                          {updateLabel && item.route === '/updates' && (
                            <>
                              <span className={updateDotClassName} aria-hidden="true" />
                              <span className="sr-only">, {updateLabel}</span>
                            </>
                          )}
                          {selected && <Check className="size-3.5" aria-hidden="true" />}
                        </Link>
                      </DropdownMenuItem>
                    );
                  })}
                </DropdownMenuContent>
              </DropdownMenu>
            </SidebarMenuItem>
          );
        })}
      </SidebarMenu>
    </SidebarGroup>
  );
}
