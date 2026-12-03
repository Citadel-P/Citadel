/** Match a resource family without confusing similarly prefixed routes. */
export function isSidebarRouteActive(pathname: string, route?: string | null) {
  if (!route) return false;
  if (route === '/') return pathname === '/';
  return pathname === route || pathname.startsWith(`${route}/`);
}
