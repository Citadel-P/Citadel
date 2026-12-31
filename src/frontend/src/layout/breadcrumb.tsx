import { ChevronLeft } from 'lucide-react';
import { Fragment, useEffect, useMemo } from 'react';
import { Link, useLocation, useParams } from 'react-router';
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from '@/components/ui/breadcrumb';
import { usePlatformContext } from '@/lib/context/app-context';
import { useDocumentTitle } from '@/lib/hooks';
import { useSegmentTitle } from '@/lib/atoms';
import { capitalize, cn, humanizeResourceLabel } from '@/lib/utils';
import { ReversePluralResourceMap } from '@/api/types';

const segmentTitles: Record<string, string> = {
  'backup-policies': 'Backups',
  builds: 'Build Projects',
  'git-repos': 'Git Repositories',
  registries: 'Container Registries',
};

const titleizeSegment = (segment: string) =>
  segmentTitles[segment] ??
  segment
    .split('-')
    .map((s) => (s === 'oidc' ? 'OIDC' : capitalize(s)))
    .join(' ');

const singularizeSegment = (segment: string) => {
  const title = titleizeSegment(segment);
  return title.endsWith('ies') ? `${title.slice(0, -3)}y` : title.endsWith('s') ? title.slice(0, -1) : title;
};

export function useBreadcrumbItems() {
  const { pathname } = useLocation();
  const params = useParams();
  const { currentPlatform } = usePlatformContext();
  const [segmentTitle, setSegmentTitle] = useSegmentTitle();

  const segments = useMemo(() => {
    const pathSegments = pathname.split('/').filter(Boolean);
    return pathSegments.length === 0 ? ['dashboard'] : pathSegments;
  }, [pathname]);

  const { platformId, type, resourceId, id } = params;

  useEffect(() => {
    setSegmentTitle(null);
  }, [resourceId, id, setSegmentTitle]);

  return useMemo(() => {
    const result: { title: string; link?: string }[] = [];
    let pathAcc = '';

    for (let i = 0; i < segments.length; i++) {
      const segment = segments[i];
      pathAcc += `/${segment}`;

      if (segment === 'edit') {
        continue;
      }

      // Platform ID -> use platform name
      if (segment === platformId) {
        result.push({
          title: currentPlatform?.name ?? 'Platform',
          link: `/platforms/edit/${platformId}`,
        });
        continue;
      }

      // Resource ID -> use resource name
      if (segment === resourceId || segment === id) {
        const name = segmentTitle?.name.replace(/^\//, '');
        const collection = segments[i - 1] === 'edit' ? segments[i - 2] : segments[i - 1];
        result.push({ title: name || singularizeSegment(collection ?? 'Resource'), link: pathAcc });
        continue;
      }

      // Static “add” -> “Add ResourceName”
      // /platforms/:id/:type/add
      // /:type/add
      if (segment === 'add') {
        const previousSegment = segments[i - 1];
        const typeStr =
          previousSegment && previousSegment !== type ? previousSegment : (type ?? previousSegment ?? 'Resource');
        const formattedType = typeStr
          .split('-')
          .map((s) => capitalize(s))
          .join('');
        const resourceKey = formattedType as keyof typeof ReversePluralResourceMap;
        const mapped =
          previousSegment && (previousSegment !== type || previousSegment === 'git-repos')
            ? singularizeSegment(previousSegment)
            : humanizeResourceLabel(ReversePluralResourceMap[resourceKey] ?? formattedType);
        result.push({ title: `${capitalize(segment)} ${mapped}`, link: pathAcc });
        continue;
      }

      if (segment === 'activities' && i === 0) {
        result.push({ title: 'History', link: pathAcc });
        continue;
      }

      // Known static collections
      if (segment === 'platforms') {
        result.push({ title: 'Platforms', link: '/platforms' });
        continue;
      }

      // Resource type (containers, networks, images, volumes…)
      if (segment === type) {
        result.push({ title: titleizeSegment(segment), link: pathAcc });
        continue;
      }

      // Fallback
      result.push({ title: titleizeSegment(segment), link: pathAcc });
    }

    // Last breadcrumb is active -> no link
    if (result.length > 0) result[result.length - 1].link = undefined;

    return result;
  }, [segments, platformId, type, resourceId, id, currentPlatform, segmentTitle]);
}

function documentTitleParts(crumbs: { title: string }[]) {
  const titles = crumbs.map((crumb) => crumb.title);
  return (titles.length > 2 && titles[0] === 'Platforms' ? titles.slice(1) : titles).reverse();
}

export function BreadcrumbTrail({ className, compact = false }: { className?: string; compact?: boolean }) {
  const crumbs = useBreadcrumbItems();
  useDocumentTitle(...documentTitleParts(crumbs));
  const textClassName = compact
    ? 'text-sm cursor-pointer max-w-40 truncate max-sm:p-1.5 sm:max-w-64'
    : 'hover:text-primary text-sm cursor-pointer';
  const pageClassName = compact
    ? 'text-foreground text-sm font-medium max-w-40 truncate sm:max-w-64'
    : 'text-muted-foreground text-sm';

  return (
    <Breadcrumb className={className}>
      <BreadcrumbList
        className={
          compact ? cn('flex-nowrap overflow-hidden', crumbs.length > 1 && 'max-sm:-ml-1.5 max-sm:gap-0') : undefined
        }>
        {crumbs.map((crumb, i) => (
          <Fragment key={i}>
            <BreadcrumbItem
              className={
                compact
                  ? cn(
                      'min-w-0',
                      i < crumbs.length - 2 && 'max-sm:hidden',
                      i === crumbs.length - 2 && 'max-sm:shrink-0',
                    )
                  : undefined
              }>
              {crumb.link ? (
                <BreadcrumbLink asChild className={textClassName}>
                  <Link to={crumb.link} title={crumb.title}>
                    {compact && i === crumbs.length - 2 ? (
                      <>
                        <ChevronLeft aria-hidden="true" className="size-4 sm:hidden" />
                        <span className="max-sm:sr-only">{crumb.title}</span>
                      </>
                    ) : (
                      crumb.title
                    )}
                  </Link>
                </BreadcrumbLink>
              ) : (
                <BreadcrumbPage className={pageClassName} title={crumb.title}>
                  {crumb.title}
                </BreadcrumbPage>
              )}
            </BreadcrumbItem>

            {i < crumbs.length - 1 && (
              <BreadcrumbSeparator className={cn('shrink-0 text-[1px]', compact && 'max-sm:hidden')} />
            )}
          </Fragment>
        ))}
      </BreadcrumbList>
    </Breadcrumb>
  );
}

export default function BreadCrumb({ isSticky }: { isSticky: boolean }) {
  return (
    <div className={`sticky top-0 z-40 mx-auto px-4 lg:container sm:px-6 ${isSticky ? 'pt-0' : 'pt-3'}`}>
      <div className={`w-full border-border bg-background p-4 ${isSticky ? 'shadow-sm rounded-b-none' : 'rounded-lg'}`}>
        <BreadcrumbTrail />
      </div>
    </div>
  );
}
