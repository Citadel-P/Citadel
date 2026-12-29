import { type ReactNode, useState } from 'react';
import { ArrowRight, ArrowUpRight, ChevronDown, Clock, Cpu, Info, Package, Tag } from 'lucide-react';
import {
  AutoUpdateStatus,
  type AutoUpdateState,
  type ImageUpdateRelease,
  type ImageUpdateTarget,
} from '@/api/generated/api.types';
import { cn, formatId } from '@/lib/utils';
import { parseCitadelDate } from '@/lib/date-time';
import { Popover, PopoverAnchor, PopoverContent } from '@/components/ui/popover';
import { UPDATE_STATUS_UI, UpdateStatusIcon } from './common';
import { CopyToClipboard } from './copy-to-clipboard';
import { ProfileTimestamp } from './timestamp';
import { useHoverPopover } from './use-hover-popover';

export function UpdateStatusPopover({
  status,
  children,
  className,
}: {
  status?: AutoUpdateStatus;
  children: ReactNode;
  className?: string;
}) {
  const { open, changeOpen, triggerProps, contentProps, titleId } = useHoverPopover();
  return (
    <Popover open={open} onOpenChange={changeOpen}>
      <PopoverAnchor asChild>
        <button
          {...triggerProps}
          type="button"
          className="inline-flex min-h-5 items-center gap-1.5 hover:underline aria-expanded:underline">
          {status ? <UpdateStatusIcon updateStatus={status} /> : <Info aria-hidden className="size-3.5" />}
          <span id={titleId}>{status ? UPDATE_STATUS_UI[status].label : 'Image details'}</span>
        </button>
      </PopoverAnchor>
      <PopoverContent
        {...contentProps}
        align="start"
        className={cn(
          'max-h-[min(32rem,var(--radix-popover-content-available-height))] w-[min(26rem,calc(100vw-1.5rem))] overflow-y-auto overscroll-contain rounded-xl whitespace-normal shadow-lg',
          className,
        )}>
        {children}
      </PopoverContent>
    </Popover>
  );
}

const releaseFor = (target?: ImageUpdateTarget) => {
  const release = target?.release;
  const version = target?.availableVersion?.replace(/^v/, '');
  if (!release || !version || target?.currentVersion?.replace(/^v/, '') === version) return;
  const { repository, tag, url } = release;
  if (tag.replace(/^v/, '') !== version) return;
  if (!/^[\w-]+\/(?!\.{1,2}$)[\w.-]+$/.test(repository) || !/^v?\d[\w.+-]*$/.test(tag)) return;
  if (url === `https://github.com/${repository}/releases/tag/${encodeURIComponent(tag)}`) return release;
};

function ReleaseLink({ release, showSource = false }: { release: ImageUpdateRelease; showSource?: boolean }) {
  const source = `${release.repository} · ${release.tag}`;
  return (
    <a
      className="inline-flex min-w-0 max-w-full items-center gap-0.5 font-medium text-primary hover:underline"
      href={release.url}
      title={showSource ? 'View release on GitHub' : source}
      target="_blank"
      rel="noopener noreferrer">
      {showSource && <Tag aria-hidden className="mr-1 size-3.5 shrink-0" />}
      <span className={showSource ? 'wrap-anywhere' : 'whitespace-nowrap'}>{showSource ? source : 'View release'}</span>
      <ArrowUpRight aria-hidden className="size-3.5 shrink-0" />
    </a>
  );
}

function Versions({ target }: { target?: ImageUpdateTarget }) {
  const current = target?.currentVersion;
  const available = target?.availableVersion;
  if (!current && !available) return <span>Image changed · version unknown</span>;
  return (
    <>
      <span className="font-mono font-medium text-foreground">
        {current === available ? current : `${current || 'Unknown'} → ${available || 'Unknown'}`}
      </span>
      {current === available && <span> · {target?.rebuilt ? 'Same version · image rebuilt' : 'Image changed'}</span>}
    </>
  );
}

type ImageComparison = Pick<AutoUpdateState, 'imageDetails' | 'currentDigest' | 'remoteDigest'> & {
  lastCheckedAt?: string;
  serviceName?: string;
};

function platformName(target: ImageUpdateTarget) {
  return [target.os, target.architecture, target.variant].filter(Boolean).join('/');
}

function ImageDigest({ label, value, compact = false }: { label: string; value?: string | null; compact?: boolean }) {
  if (!value) return null;
  return (
    <>
      <dt className={compact ? 'sr-only' : undefined}>{label} digest</dt>
      <dd className="min-w-0">
        <CopyToClipboard
          textToCopy={value}
          transform={compact ? formatId : undefined}
          copyLabel={`Copy ${label.toLowerCase()} image digest`}
          textClassName={cn('select-text font-mono text-xs', !compact && 'break-all whitespace-normal text-foreground')}
          groupClassName="gap-1 [&_button]:opacity-100 [&_button:not(:hover)_svg.text-primary]:text-muted-foreground"
        />
      </dd>
    </>
  );
}

function DigestList({ state }: { state: ImageComparison }) {
  if (!state.currentDigest && !state.remoteDigest) return null;
  return (
    <dl className="grid grid-cols-1 items-center gap-x-4 gap-y-1 border-t pt-2 @lg:grid-cols-[auto_minmax(0,1fr)]">
      <ImageDigest label="Running" value={state.currentDigest} />
      <ImageDigest label="Available" value={state.remoteDigest} />
    </dl>
  );
}

function ImageCard({
  state,
  image,
  mixedDetails,
}: {
  state: ImageComparison;
  image?: string | null;
  mixedDetails?: ReactNode;
}) {
  const [full, setFull] = useState(false);
  const targets = state.imageDetails ?? [];
  const target = mixedDetails ? undefined : targets[0];
  const current = target?.currentVersion;
  const available = target?.availableVersion;
  const release = releaseFor(target);
  const hasDigests = state.currentDigest || state.remoteDigest;
  const showVersions = Boolean(current || available);
  const checked = parseCitadelDate(state.lastCheckedAt);
  return (
    <div className="@container wrap-anywhere text-xs text-muted-foreground">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b bg-muted/20 px-4 py-3">
        <h4 className="flex min-w-0 items-center gap-2.5 text-sm font-semibold text-foreground">
          <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-primary/10 text-primary">
            <Package aria-hidden className="size-4" />
          </span>
          <span className="min-w-0">
            {image || 'Image update'}
            {state.serviceName && (
              <span className="block text-xs font-normal text-muted-foreground">
                Service <span className="font-medium text-foreground">{state.serviceName}</span>
              </span>
            )}
          </span>
        </h4>
        {!mixedDetails && targets.length > 0 && (
          <span className="flex min-w-0 flex-wrap items-center gap-1.5 font-mono">
            <Cpu aria-hidden className="size-3.5 shrink-0" />
            <span className="sr-only">Platform</span>
            {targets.map((target) => (
              <span key={platformName(target)}>{platformName(target)}</span>
            ))}
          </span>
        )}
      </div>
      <div className="space-y-3 px-4 py-3">
        {mixedDetails ??
          (!showVersions && (
            <p>
              <Versions />
            </p>
          ))}
        {(showVersions || (hasDigests && !full)) && (
          <div className="grid grid-cols-[1fr_auto_1fr] gap-x-3">
            <ArrowRight aria-hidden className="col-start-2 row-start-1 mt-6 size-4" />
            {[
              { label: 'Running', version: current, digest: state.currentDigest },
              { label: 'Available', version: available, digest: state.remoteDigest },
            ].map(({ label, version, digest }) => (
              <dl className="min-w-0" key={label}>
                <dt>{label}</dt>
                {showVersions && (
                  <dd
                    className={cn(
                      'mt-1 font-mono text-base font-semibold',
                      label === 'Available' && version ? 'text-primary' : 'text-foreground',
                    )}>
                    {version || 'Unknown'}
                  </dd>
                )}
                {!full && <ImageDigest label={label} value={digest} compact />}
                {!showVersions && !digest && <dd className="mt-1">Unknown</dd>}
              </dl>
            ))}
          </div>
        )}
        {current && current === available && <p>{target.rebuilt ? 'Same version · image rebuilt' : 'Image changed'}</p>}
        {release && <ReleaseLink release={release} showSource />}
        {full && <DigestList state={state} />}
      </div>
      {(checked || hasDigests) && (
        <div className="flex flex-wrap items-center gap-2 border-t bg-muted/20 px-4 py-2.5">
          {checked && (
            <span className="flex items-center gap-1.5">
              <Clock aria-hidden className="size-3.5 shrink-0" />
              <span>
                <span className="@max-sm:sr-only">Last successful check </span>
                <ProfileTimestamp value={state.lastCheckedAt} className="text-xs text-inherit" />
              </span>
            </span>
          )}
          {hasDigests && (
            <button
              type="button"
              aria-expanded={full}
              onClick={() => setFull(!full)}
              className="-my-1.5 ml-auto inline-flex items-center gap-1 py-1.5 font-medium text-foreground hover:underline">
              Full digests <ChevronDown aria-hidden className={cn('size-3.5', full && 'rotate-180')} />
            </button>
          )}
        </div>
      )}
    </div>
  );
}

export function ImageUpdate({
  state,
  image,
  display = 'notice',
}: {
  state: ImageComparison;
  image?: string | null;
  display?: 'notice' | 'status' | 'inline' | 'card';
}) {
  const targets = state.imageDetails ?? [];
  const first = targets[0];
  const mixed = targets.some(
    (entry) =>
      entry.currentVersion !== first.currentVersion ||
      entry.availableVersion !== first.availableVersion ||
      entry.rebuilt !== first.rebuilt ||
      entry.release?.url !== first.release?.url,
  );
  const summary = mixed ? `Image changed on ${targets.length} platforms` : <Versions target={first} />;
  const details = (mixed || display === 'inline') && (
    <div className="@container min-w-0 space-y-2 wrap-anywhere text-xs text-muted-foreground">
      <div className="flex flex-wrap items-center gap-x-2">{summary}</div>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 empty:hidden">
        {targets.map((target, index) => {
          const platform = platformName(target);
          const release = (mixed || index === targets.length - 1) && releaseFor(target);
          return (
            <div key={platform} className={mixed ? 'flex w-full flex-wrap items-center gap-x-3 gap-y-1' : 'contents'}>
              <span className="inline-flex min-w-0 items-center gap-1.5 font-mono text-foreground">
                <Cpu aria-hidden className="size-3.5 shrink-0 text-muted-foreground" />
                <span className="sr-only">Platform</span>
                {platform}
              </span>
              {mixed && <Versions target={target} />}
              {release && <ReleaseLink release={release} showSource />}
            </div>
          );
        })}
      </div>
      {display === 'inline' && <DigestList state={state} />}
    </div>
  );
  if (display === 'inline') return details;

  const content = <ImageCard state={state} image={image} mixedDetails={mixed ? details : undefined} />;
  if (display === 'card') return content;

  const card = (
    <UpdateStatusPopover className="p-0" status={display === 'status' ? AutoUpdateStatus.UpdateAvailable : undefined}>
      {content}
    </UpdateStatusPopover>
  );

  if (display === 'status') return card;
  const release = !mixed && releaseFor(first);
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 wrap-anywhere text-xs">
      {summary}
      {release && <ReleaseLink release={release} />}
      {card}
    </div>
  );
}
