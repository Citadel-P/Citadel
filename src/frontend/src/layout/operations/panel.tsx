import { useMatch, useSearchParams } from 'react-router';
import { useContext, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import {
  CheckCircle2,
  ChevronUp,
  CircleDashed,
  CircleX,
  Clock3,
  LoaderCircle,
  Pin,
  PinOff,
  Server,
  TriangleAlert,
  X,
} from 'lucide-react';
import { resourceColor } from '@/components/custom/category-colors';
import { resolveBadgeTone } from '@/components/custom/status-resolver';
import { statusIndicatorClass, statusTextClass } from '@/components/custom/status-tone';
import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { formatRunDuration } from '@/lib/date-time';
import { OperationsIcon } from '@/lib/icons';
import { cn } from '@/lib/utils';
import { HeaderFeed, HeaderFeedPreview, headerFeedClass, headerFeedRowClass } from '../header-feed';
import { quietIconButtonClass } from '../quiet-icon-button';
import { visuals } from '@/components/custom/operation-visuals';
import { PanelContext } from './panel-context';
import { active, completed, description, failed, labels, pinLimit, type Row } from './model';

function OperationStatus({ row, dot }: { row: Row; dot?: boolean }) {
  const value = row.status === 'Succeeded' && row.warning ? 'SucceededWithWarnings' : row.status;
  const tone = resolveBadgeTone(active(row) && row.cancellation === 'unknown' ? 'Unconfirmed' : value, 'operation');
  const Icon = {
    success: CheckCircle2,
    info: LoaderCircle,
    danger: CircleX,
    warning: TriangleAlert,
    queued: Clock3,
    unknown: CircleDashed,
    neutral: CircleX,
    idle: CircleDashed,
    special: CircleDashed,
  }[tone];
  const text = dot && value === 'SucceededWithWarnings' ? 'With warnings' : description(row);
  return (
    <span
      title={text}
      className={cn(
        'inline-flex min-w-0 items-center gap-1 font-medium',
        dot && 'max-w-[60%] shrink-0',
        statusTextClass[tone],
      )}>
      {dot ? (
        <span className={cn('size-1.5 shrink-0 rounded-full', statusIndicatorClass[tone])} />
      ) : (
        <Icon aria-hidden className={cn('size-3 shrink-0', tone === 'info' && 'motion-safe:animate-spin')} />
      )}
      <span className="truncate">{text}</span>
    </span>
  );
}

function OperationCard({
  row,
  inFeed,
  now,
  limit,
  onPin,
  onHide,
}: {
  row: Row;
  inFeed: boolean;
  now: number;
  limit: boolean;
  onPin: () => void;
  onHide?: () => void;
}) {
  const { dispatch } = useContext(PanelContext)!;
  const [Icon, category] = visuals[row.kind];
  const detailId = useId();
  const target = row.name ?? row.id;
  const title = labels[row.kind] + (target ? ' · ' + target : '');
  const acknowledge = !onHide && failed(row);
  const pinned = !!row.pinned;
  const pin = pinned ? 'Unpin' : 'Pin';
  const PinIcon = pinned ? PinOff : Pin;
  const duration =
    row.historical && row.kind === 'swarmService'
      ? '—'
      : formatRunDuration(Math.max(0, (row.finished ?? now) - row.started));
  const select = () => dispatch({ type: onHide ? 'restore' : 'select', key: row.key });
  const acknowledgeButton = acknowledge && (
    <Button
      variant="link"
      size="xs"
      className={cn('relative -mx-1.5 -my-1 text-xs', !inFeed && 'col-start-3 row-start-2 justify-self-end')}
      aria-label={'Acknowledge ' + title}
      onClick={() => dispatch({ type: 'remove', key: row.key })}>
      Acknowledge
    </Button>
  );
  const pinButton = (
    <Button
      variant="ghost"
      size={inFeed ? 'icon-xs' : 'icon-sm'}
      className={cn(
        quietIconButtonClass,
        'relative hidden lg:inline-flex',
        inFeed ? '-my-1 -mr-1' : 'col-start-4 row-span-2 row-start-1 -ml-1',
        pinned && 'text-primary',
      )}
      title={limit ? 'Unpin an operation to pin another' : pin + ' operation'}
      aria-label={pin + ' ' + title}
      aria-pressed={pinned}
      disabled={limit}
      onClick={onPin}>
      <PinIcon className="size-3.5" />
    </Button>
  );
  if (inFeed) {
    return (
      <div
        className={cn(
          headerFeedRowClass,
          'hover:bg-accent/60 focus-within:bg-accent/60 has-focus-visible:ring-2 has-focus-visible:ring-inset has-focus-visible:ring-ring',
        )}>
        <HeaderFeedPreview
          icon={Icon}
          iconClassName={resourceColor(category).chip}
          title={
            <button
              type="button"
              className="cursor-pointer outline-none after:absolute after:inset-0"
              title={title}
              aria-label={title}
              aria-describedby={detailId + ' ' + detailId + '-duration'}
              onClick={select}>
              {labels[row.kind]}
            </button>
          }
          time={
            <span id={detailId + '-duration'} className="tabular-nums">
              {duration}
            </span>
          }>
          <span id={detailId} className="flex min-w-0 flex-1 items-center gap-1.5">
            <OperationStatus row={row} dot />
            {target && (
              <>
                <span className="size-0.5 shrink-0 rounded-full bg-border" />
                <span className="line-clamp-2 min-w-0 wrap-anywhere text-muted-foreground" title={target}>
                  {target}
                </span>
              </>
            )}
          </span>
          {acknowledgeButton}
          {pinButton}
        </HeaderFeedPreview>
      </div>
    );
  }
  return (
    <div
      className={cn(
        'relative grid min-w-0 grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1 bg-popover px-4 py-3 text-popover-foreground hover:bg-accent/50 focus-within:bg-accent/50 has-focus-visible:ring-2 has-focus-visible:ring-inset has-focus-visible:ring-ring max-sm:gap-x-2 max-sm:px-3 lg:grid-cols-[auto_minmax(0,1fr)_auto_auto] lg:pr-2',
        onHide && 'grid-cols-[auto_minmax(0,1fr)_auto_auto] pr-2 max-sm:pr-2',
      )}>
      <span
        aria-hidden
        className={cn(
          'row-span-2 flex size-8 items-center justify-center rounded-lg border',
          resourceColor(category).chip,
        )}>
        <Icon className="size-4" />
      </span>
      <div className="col-span-2 flex min-w-0 items-start justify-between gap-2">
        <button
          type="button"
          className="line-clamp-2 min-w-0 text-left text-sm font-medium leading-5 wrap-anywhere outline-none after:absolute after:inset-0"
          title={onHide ? 'Restore ' + title : title}
          aria-label={onHide ? 'Restore ' + title : undefined}
          aria-describedby={detailId + ' ' + detailId + '-duration'}
          onClick={select}>
          {onHide && <ChevronUp aria-hidden className="mr-1 inline size-3.5 text-muted-foreground" />}
          <span id={detailId + '-title'}>{title}</span>
        </button>
        <span id={detailId + '-duration'} className="shrink-0 text-xs leading-5 text-muted-foreground tabular-nums">
          {duration}
        </span>
      </div>
      <span
        id={detailId}
        aria-live={onHide ? 'polite' : undefined}
        className={cn(
          'col-start-2 row-start-2 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs leading-4 text-muted-foreground',
          !acknowledge && 'col-span-2',
        )}>
        <OperationStatus row={row} />
        {row.platform && (
          <span className="inline-flex min-w-0 items-center gap-1" title={row.platform}>
            <Server aria-hidden className="size-3 shrink-0" />
            <span className="truncate">{row.platform}</span>
          </span>
        )}
      </span>
      {acknowledgeButton}
      {onHide ? (
        <Button
          variant="ghost"
          size="icon-sm"
          className={cn(quietIconButtonClass, 'relative col-start-4 row-span-2 row-start-1 -ml-1')}
          title="Hide minimized operation"
          aria-label="Hide minimized operation"
          aria-describedby={detailId + '-title'}
          onClick={onHide}>
          <X />
        </Button>
      ) : (
        pinButton
      )}
    </div>
  );
}

export function OperationsPanel() {
  const panel = useContext(PanelContext);
  const list = useRef<HTMLDivElement>(null);
  const tray = useRef<HTMLElement>(null);
  const [now, tick] = useState(Date.now);
  const rows = panel?.rows ?? [];
  const open = !!panel?.open;
  const pinned = rows.filter((row) => row.pinned).length;
  const [params] = useSearchParams();
  const viewing = useMatch('/workflows') && params.get('run');
  const visible = rows.filter(
    (row) => (row.minimized || row.pinned) && !(viewing && row.kind === 'workflow' && row.id === viewing),
  );
  const minimized = visible.some((row) => row.minimized);
  const showTray = !open && visible.length > 0;
  useLayoutEffect(() => {
    const element = tray.current;
    if (!showTray || !element) return;
    // Sonner lives outside the header. Reserve only the visible height, even when the cards scroll.
    const measure = () => document.body.style.setProperty('--operation-tray-height', element.offsetHeight + 'px');
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => {
      observer.disconnect();
      document.body.style.removeProperty('--operation-tray-height');
    };
  }, [showTray]);
  const running = rows.filter(active).length;
  const uncertain = rows.filter((row) => row.status === 'Unconfirmed').length;
  const failures = rows.filter(failed).length - uncertain;
  const counts = [
    running && running + ' active',
    failures && failures + ' failed',
    uncertain && uncertain + ' unconfirmed',
  ].filter((count) => typeof count === 'string');
  const summary =
    'Operations, ' +
    running +
    ' active, ' +
    failures +
    ' failed' +
    (uncertain ? ', ' + uncertain + ' unconfirmed' : '');
  const finished = rows.filter(completed);
  const timed = open ? running > 0 : visible.some(active);
  useEffect(() => {
    if (!timed) return;
    const frame = requestAnimationFrame(() => tick(Date.now()));
    const timer = window.setInterval(() => tick(Date.now()), 1000);
    return () => {
      cancelAnimationFrame(frame);
      window.clearInterval(timer);
    };
  }, [timed]);
  if (!panel) return null;
  const { dispatch } = panel;
  function card(row: Row, inFeed = true) {
    return (
      <OperationCard
        key={row.key}
        row={row}
        inFeed={inFeed}
        now={now}
        onHide={!inFeed && row.minimized ? () => dispatch({ type: 'hide', key: row.key }) : undefined}
        limit={!row.pinned && pinned >= pinLimit}
        onPin={() => dispatch({ type: 'pin', key: row.key })}
      />
    );
  }
  return (
    <>
      <Popover
        open={open}
        onOpenChange={(next) => {
          if (next !== open) dispatch({ type: 'toggle' });
        }}>
        <PopoverTrigger asChild>
          <Button
            variant="ghost"
            size="icon-sm"
            title={summary}
            className={cn('relative', quietIconButtonClass)}
            aria-label={summary}>
            <OperationsIcon className="size-4" />
            {running > 0 && (
              <span
                aria-hidden
                className="absolute -right-1 -top-1 min-w-4 rounded-full bg-status-info-foreground px-1 text-3xs font-semibold leading-4 text-background">
                {running > 99 ? '99+' : running}
              </span>
            )}
            {(failures > 0 || uncertain > 0) && (
              <span
                aria-hidden
                className="absolute right-0 bottom-0 size-2 rounded-full bg-status-queued ring-2 ring-sidebar"
              />
            )}
          </Button>
        </PopoverTrigger>
        <PopoverContent
          ref={list}
          role="region"
          aria-label="Operations"
          tabIndex={-1}
          align="end"
          collisionPadding={8}
          onOpenAutoFocus={(event) => {
            event.preventDefault();
            list.current?.focus();
          }}
          className={cn(
            headerFeedClass,
            'max-h-(--radix-popover-content-available-height) motion-reduce:animate-none',
          )}>
          <HeaderFeed
            title="Operations"
            subtitle="Recent runs in this tab"
            counts={counts}
            empty={{
              icon: OperationsIcon,
              title: 'No operations yet',
              description: 'Operations you start in this tab will appear here.',
            }}
            to="/activities?view=operations"
            onNavigate={() => dispatch({ type: 'toggle' })}>
            {rows.length ? (
              <>
                {rows.filter((row) => !completed(row)).map((row) => card(row))}
                {finished.length > 0 && (
                  <>
                    <div className="flex items-center justify-between bg-muted/40 py-1.5 pr-3 pl-4">
                      <h3 className="text-xs font-medium text-muted-foreground">Completed ({finished.length})</h3>
                      <Button size="xs" variant="ghost" onClick={() => dispatch({ type: 'clear' })}>
                        Clear completed
                      </Button>
                    </div>
                    {finished.map((row) => card(row))}
                  </>
                )}
              </>
            ) : null}
          </HeaderFeed>
        </PopoverContent>
      </Popover>
      {showTray && (
        <aside
          ref={tray}
          data-slot="operation-tray"
          aria-label={minimized ? 'Minimized operations' : 'Pinned operations'}
          className={cn(
            'fixed right-2 bottom-[var(--operation-tray-bottom,1rem)] z-30 max-h-[min(45dvh,20rem)] w-[min(25rem,calc(100vw-1rem))] divide-y overflow-y-auto overscroll-contain rounded-xl border bg-popover shadow-lg sm:right-4',
            !minimized && 'hidden lg:block',
          )}>
          {visible.map((row) => (
            <div key={row.key} className={cn(!row.minimized && 'max-lg:hidden')}>
              {card(row, false)}
            </div>
          ))}
        </aside>
      )}
    </>
  );
}
