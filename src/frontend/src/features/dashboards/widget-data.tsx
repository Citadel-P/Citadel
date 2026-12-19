import { useDashboardRead } from './use-dashboard-read';
import { MarkdownDescription } from '@/components/custom/markdown-description';
import { DashboardFleetMeasure } from '@/api/generated/api.types';
import { monitoringLink } from '@/lib/monitoring-link';
import { Link } from 'react-router';
import { lazy, Suspense, useContext, useMemo, type ReactNode } from 'react';
import { usePlatformInventory } from '@/lib/context/app-context';
import type { DashboardMetricSource, DashboardSourceView, PlatformView } from '@/api/generated/api.types';
import { Skeleton } from '@/components/ui/skeleton';
import { Button } from '@/components/ui/button';
import { FleetTile } from './fleet';
import { MaintenanceTiles } from './maintenance';
import { StateIndicator } from '@/components/custom/state-indicator';
import { CitadelIcons } from '@/lib/icons';
import { HealthCard } from '@/components/custom/health-card';
import { Activity, ArrowUpRight } from 'lucide-react';
import { ResourceMenu, WorkloadDetail } from './resource-rows';
import { validLink } from './catalogue';
import type { MetricTile, DashboardRequirements } from './requirements';
import { sourcePath } from './source-path';
const MetricHistory = lazy(() => import('./metrics').then((m) => ({ default: m.MetricHistory })));
import { DashboardRangeClock } from './range-clock';
import { TileSlots } from './tile-slots';
import { Tile, WidgetNotice, WidgetSkeleton } from './tile';

type Options = { tags: string[]; range: number; enabled: boolean; interval: number | false };
type Resolved = {
  kind: DashboardMetricSource['kind'];
  ids: string[];
  rows: DashboardSourceView[];
  pending: boolean;
  failed: boolean;
};
function SourceReads({
  batches,
  enabled,
  tags,
  children,
  collected = [],
}: {
  batches: { kind: Resolved['kind']; ids: string[] }[];
  collected?: Resolved[];
  children: (data: Resolved[]) => ReactNode;
} & Omit<Options, 'range' | 'interval'>) {
  const [batch, ...rest] = batches;
  const read = useDashboardRead(
    'listDashboardSources',
    { query: { kind: batch.kind, tags, ids: batch.ids.join(','), limit: batch.ids.length } },
    { enabled, retry: false },
  );
  const data = [
    ...collected,
    {
      ...batch,
      rows: read.isError ? [] : (read.data?.data ?? []),
      pending: !enabled || read.isLoading,
      failed: read.isError,
    },
  ];
  return rest.length ? (
    <SourceReads batches={rest} enabled={enabled} tags={tags} collected={data}>
      {children}
    </SourceReads>
  ) : (
    children(data)
  );
}
function MetricSources({
  kind,
  tiles,
  platforms,
  platformsLoading,
  data,
  range,
  interval,
  enabled,
}: {
  kind: Resolved['kind'];
  tiles: MetricTile[];
  platforms: ReadonlyMap<string, PlatformView>;
  platformsLoading: boolean;
  data: Resolved[];
} & Options) {
  const ids = [...new Set(tiles.map((t) => t.settings.source.id))];
  return (
    <>
      {ids.map((id) => {
        const subset = tiles.filter((t) => t.settings.source.id === id);
        const batch = data.find((b) => b.kind === kind && b.ids.includes(id));
        const row = batch?.rows.find((r) => r.id === id);
        if (!row || !row.matchesTags || batch?.pending) {
          const placeholder = batch?.failed
            ? 'Could not load the chart source.'
            : row
              ? 'Outside current filter.'
              : 'Resource unavailable.';
          return subset.map((w) => (
            <Tile key={w.id} tile={w} pending={!enabled || batch?.pending}>
              {batch?.pending ? <WidgetSkeleton kind="Metrics" /> : <p>{placeholder}</p>}
            </Tile>
          ));
        }
        const platformId = kind === 'Platform' ? row.id : row.platformId;
        const platform = platformId ? platforms.get(platformId) : undefined;
        const label = kind !== 'Platform' && platform ? `${row.name} · ${platform.name}` : row.name;
        const link = sourcePath(kind, row);
        const footer = (
          <div className="dashboard-metric-footer flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
            <Link
              className="table-link max-w-full truncate rounded border bg-muted/35 px-2 py-0.5 font-mono text-xs font-medium text-foreground"
              title={label}
              to={link}>
              {label}
            </Link>
            <span>{range % 60 === 0 ? range / 60 + 'h' : range + 'm'} · Auto scale</span>
            <Link
              className="table-link ml-auto inline-flex items-center gap-1"
              to={monitoringLink(link, kind, 'stats', range)}>
              Full statistics <ArrowUpRight aria-hidden="true" className="size-3" />
            </Link>
          </div>
        );
        // Keep unavailable sources out of the lazy chart bundle and history cache.
        if (row.exceedsChartSeriesLimit || (kind === 'SwarmService' && (!row.dockerServiceId || !platform))) {
          const pending = kind === 'SwarmService' && !!row.dockerServiceId && platformsLoading;
          return subset.map((tile) => (
            <Tile key={tile.id} tile={tile} pending={pending}>
              {pending ? (
                <WidgetSkeleton kind="Metrics" />
              ) : row.exceedsChartSeriesLimit ? (
                <p>This stack has more than eight recorded service identities.</p>
              ) : (
                <WidgetNotice>
                  {row.dockerServiceId
                    ? 'Service statistics require access to the hosting platform.'
                    : 'No Docker service is linked yet. Check the service’s deployment status.'}
                </WidgetNotice>
              )}
              {footer}
            </Tile>
          ));
        }
        return (
          <Suspense
            key={id}
            fallback={subset.map((w) => (
              <Tile key={w.id} tile={w} pending>
                <WidgetSkeleton kind="Metrics" />
              </Tile>
            ))}>
            <MetricHistory
              tiles={subset}
              source={subset[0].settings.source}
              row={row}
              platform={platform}
              footer={footer}
              minutes={range}
              interval={interval}
            />
          </Suspense>
        );
      })}
    </>
  );
}
export function SupplementalTiles({ plan, ...options }: Options & { plan: DashboardRequirements }) {
  const editing = useContext(TileSlots)?.editing;
  const { metrics, notes, maintenance, fleet, watches, batches } = plan;
  const { platforms, isLoading: platformsLoading } = usePlatformInventory();
  const hasSources = batches.length > 0;
  const platformsById = useMemo(() => {
    const index = new Map<string, PlatformView>();
    if (hasSources && platforms) for (const platform of platforms) index.set(platform.id, platform);
    return index;
  }, [hasSources, platforms]);
  const previewLimits = new Map<string, number>();
  for (const { settings } of fleet) {
    if (settings.kind === 'NeedsAttention') {
      const key = [...settings.kinds].sort().join(',');
      previewLimits.set(key, Math.max(settings.limit, previewLimits.get(key) ?? 0));
    }
  }

  return (
    <>
      {fleet.map((tile) => (
        <FleetTile
          key={tile.id}
          tile={tile}
          {...options}
          hasSummary={fleet.some(
            (w) => w.settings.kind === 'FleetSummary' && w.settings.measures.includes(DashboardFleetMeasure.Alerts),
          )}
          previewLimit={
            tile.settings.kind === 'NeedsAttention'
              ? previewLimits.get([...tile.settings.kinds].sort().join(','))
              : undefined
          }
        />
      ))}
      {notes.map((w) => (
        <Tile key={w.id} tile={w}>
          {editing && !w.settings.text && !w.settings.links.length ? (
            <p className="text-muted-foreground">Add a note or link in widget settings.</p>
          ) : (
            <MarkdownDescription allowLink={validLink}>{w.settings.text}</MarkdownDescription>
          )}
          <ul>
            {w.settings.links
              .filter((l) => validLink(l.href))
              .map((l, i) => (
                <li key={i}>
                  <Button variant="link" size="sm" asChild>
                    {l.href.startsWith('/') ? (
                      <Link to={l.href}>{l.label}</Link>
                    ) : (
                      <a href={l.href} rel="noreferrer">
                        {l.label}
                      </a>
                    )}
                  </Button>
                </li>
              ))}
          </ul>
        </Tile>
      ))}
      {hasSources && (
        <SourceReads {...options} batches={batches}>
          {(data) => (
            <>
              {watches.map((tile) => {
                const groups = tile.settings.pins.map((p) =>
                  data.find((b) => b.kind === p.kind && b.ids.includes(p.id)),
                );
                return (
                  <Tile tile={tile} key={tile.id} pending={groups.some((b) => b?.pending)}>
                    <ul className="divide-y">
                      {tile.settings.pins.map((pin, i) => {
                        const { kind } = pin;
                        const batch = groups[i];
                        const row = batch?.rows.find((r) => r.id === pin.id);
                        const host =
                          kind !== 'Platform' && row?.platformId ? platformsById.get(row.platformId)?.name : undefined;
                        const Icon = CitadelIcons[kind];
                        return (
                          <li className="group flex min-h-10 items-center gap-2 py-1" key={kind + pin.id}>
                            <Icon className="size-4" />
                            {!row ? (
                              batch?.pending ? (
                                <Skeleton role="status" aria-label="Loading resource" className="h-4 w-32" />
                              ) : batch?.failed ? (
                                'Source read unavailable.'
                              ) : (
                                'Resource unavailable.'
                              )
                            ) : !row.matchesTags ? (
                              'Outside current filter.'
                            ) : (
                              <>
                                <div className="min-w-0 flex-1">
                                  <Link className="table-link block truncate" to={sourcePath(kind, row)}>
                                    {row.name}
                                  </Link>
                                  {host && (
                                    <p className="truncate text-xs text-muted-foreground" title={host}>
                                      {host}
                                    </p>
                                  )}
                                </div>
                                <StateIndicator
                                  decorative
                                  kind={kind === 'Platform' ? 'platform' : undefined}
                                  value={row.status}
                                />
                                {row.status}
                                {kind !== 'Platform' && row.platformId && (
                                  <HealthCard
                                    title={row.name}
                                    resourceName={row.name}
                                    triggerLabel={'View health for ' + row.name}
                                    trigger={<Activity className="size-4" />}
                                    status={null}
                                    summary={
                                      <div className="flex items-center justify-between gap-3 text-sm">
                                        <span className="text-muted-foreground">Workload state</span>
                                        <span className="flex items-center gap-2">
                                          <StateIndicator decorative value={row.status} />
                                          {row.status}
                                        </span>
                                      </div>
                                    }
                                    renderDetails={() => <WorkloadDetail kind={kind} id={row.id} />}
                                  />
                                )}
                                <ResourceMenu
                                  path={sourcePath(kind, row)}
                                  kind={kind}
                                  range={options.range}
                                  logs={row.canViewLogs}
                                />
                              </>
                            )}
                          </li>
                        );
                      })}
                    </ul>
                  </Tile>
                );
              })}
              <DashboardRangeClock
                minutes={options.range}
                live={metrics.size > 0 && options.enabled && !!options.interval}>
                {[...metrics].map(([kind, tiles]) => (
                  <MetricSources
                    {...options}
                    platforms={platformsById}
                    platformsLoading={platformsLoading}
                    data={data}
                    key={kind}
                    kind={kind}
                    tiles={tiles}
                  />
                ))}
              </DashboardRangeClock>
            </>
          )}
        </SourceReads>
      )}
      {maintenance.length > 0 && <MaintenanceTiles {...options} tiles={maintenance} />}
    </>
  );
}
