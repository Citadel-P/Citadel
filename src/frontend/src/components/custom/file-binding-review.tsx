import { useState, type ReactNode } from 'react';
import {
  ArrowRight,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  CircleDashed,
  FileText,
  TriangleAlert,
} from 'lucide-react';
import { BindingKindBadge } from './binding-kind-badge';
import { StateBadge } from './state-badge';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import type { FileBinding } from '@/api/generated/api.types';
import type { ComposeVariable } from '@/lib/compose-files';
import type { bindingReview } from '@/lib/file-bindings';

type BindingRow = ReturnType<typeof bindingReview>['rows'][number];

type SourceRow = Omit<ComposeVariable, 'binding'> & {
  binding?: Pick<FileBinding, 'scope' | 'kind'>;
  destinations?: string[];
};

export function VariableReferences({
  rows,
  links = [],
  defaultExpanded = false,
  editable,
  change,
  goTo,
  missingHint = 'Add missing values in Bindings or select an environment file for Compose interpolation.',
}: {
  rows: (BindingRow | SourceRow)[];
  missingHint?: string;
  links?: FileBinding[];
  defaultExpanded?: boolean;
  editable?: boolean;
  change?: (links: FileBinding[]) => void;
  goTo: (line: number) => void;
}) {
  if (!rows.length) return null;
  const bindings = rows.filter((row) => 'linked' in row);
  const matches = bindings.filter((row) => row.proposed && !row.linked && !row.stale);
  const needsReview = bindings.filter((row) => row.stale || row.blocked || (row.proposed && !row.linked)).length;
  const missing = rows.filter((row) => 'status' in row && row.status === 'missing').length;
  const defaults = rows.filter((row) => 'status' in row && row.status === 'default').length;
  const first = rows[0];
  const sharedCheck =
    'status' in first &&
    first.status === 'deferred' &&
    rows.every((row) => 'status' in row && row.status === 'deferred' && row.source === first.source);
  const allLinked = bindings.length > 0 && bindings.every((row) => row.linked);
  return (
    <ReferenceSection
      title="Variable references"
      expanded={defaultExpanded || !!missing || !!needsReview}
      count={rows.length}
      summary={
        <>
          {defaults > 0 && (
            <span className="font-normal text-muted-foreground">
              {defaults} using {defaults === 1 ? 'a default' : 'defaults'}
            </span>
          )}
          {sharedCheck && (
            <span className="ml-auto">
              <ReferenceSource row={first} />
            </span>
          )}
          {missing || needsReview ? (
            <StateBadge
              value={missing ? `${missing} missing` : `${needsReview} to review`}
              tone="warning"
              indicator={<TriangleAlert />}
              className="ml-auto min-h-5 font-normal"
            />
          ) : (
            allLinked && <span className="ml-auto font-normal text-muted-foreground">Linked to Citadel</span>
          )}
        </>
      }>
      <div className="max-h-80 divide-y overflow-y-auto border-t">
        {rows.map((row) => {
          const name = 'key' in row ? row.key : row.name;
          const remaining = () => links.filter((link) => link.name !== name);
          return (
            <div
              key={String('local' in row && row.local) + name}
              className="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-2">
              <ReferenceName name={name} lines={row.lines} goTo={goTo} destinations={row.destinations} />
              <div className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2">
                {'status' in row ? (
                  <>
                    {row.hint && <span className="text-muted-foreground">{row.hint}</span>}
                    {!sharedCheck && <ReferenceSource row={row} />}
                  </>
                ) : (
                  <>
                    <BindingSource row={row} />
                    {editable && row.proposed && !row.linked && (
                      <Button
                        variant="outline"
                        type="button"
                        size="xs"
                        onClick={() => change?.([...remaining(), row.proposed!])}>
                        {row.linkLabel}
                      </Button>
                    )}
                    {editable && (row.linked || row.stale) && (
                      <Button variant="ghost" type="button" size="xs" onClick={() => change?.(remaining())}>
                        Unlink
                      </Button>
                    )}
                  </>
                )}
              </div>
            </div>
          );
        })}
      </div>
      {missing > 0 && <p className="border-t px-4 py-2 text-muted-foreground">{missingHint}</p>}
      {editable && matches.length > 0 && (
        <div className="flex flex-wrap items-center gap-3 border-t px-4 py-2">
          <span className="text-xs text-muted-foreground">
            Citadel replaces linked placeholders at deploy time. Compose or your app handles the rest.
          </span>
          {matches.length > 1 && (
            <Button
              type="button"
              size="xs"
              variant="outline"
              className="ml-auto"
              onClick={() => change?.([...links, ...matches.map((row) => row.proposed!)])}>
              Link all ({matches.length})
            </Button>
          )}
        </div>
      )}
    </ReferenceSection>
  );
}

function ReferenceSource({ row }: { row: SourceRow }) {
  if (row.binding) return <BindingSourceLabel binding={row.binding} />;
  if (row.sops)
    return (
      <>
        <BindingKindBadge kind="Secret" label="SOPS" />
        <span className="break-all text-muted-foreground">{row.source}</span>
      </>
    );
  if (row.status === 'missing')
    return (
      <StateBadge value={row.source} tone="warning" indicator={<TriangleAlert />} className="min-h-5 font-normal" />
    );
  return (
    <Badge variant="secondary" className="max-w-full break-all whitespace-normal font-normal">
      {row.status === 'resolved' ? <FileText /> : <CircleDashed />}
      {row.source}
    </Badge>
  );
}

function BindingSource({ row }: { row: BindingRow }) {
  if (row.local) return <span className="text-muted-foreground">Defined in this file</span>;
  const warning = row.stale ? 'Review source' : row.proposed && !row.linked ? 'Not linked' : undefined;
  return (
    <>
      {warning ? (
        <StateBadge value={warning} tone="warning" indicator={<TriangleAlert />} className="min-h-5 font-normal" />
      ) : (
        !row.linked && !row.blocked && <span className="text-muted-foreground">Not linked</span>
      )}
      {row.blocked && (
        <span className="flex items-center gap-1 text-status-warning-foreground">
          <TriangleAlert className="size-3.5 shrink-0" /> Secret links require a service-only environment file
        </span>
      )}
      {row.proposed && <BindingSourceLabel binding={row.proposed} />}
    </>
  );
}

function BindingSourceLabel({ binding }: { binding: Pick<FileBinding, 'scope' | 'kind'> }) {
  return (
    <span className="inline-flex items-center gap-1.5 text-muted-foreground">
      {binding.scope === 'Global' && 'Global'}
      <BindingKindBadge kind={binding.kind} />
    </span>
  );
}

export function ReferenceName({
  name,
  lines,
  goTo,
  destinations,
}: {
  name: string;
  lines: number[];
  goTo: (line: number) => void;
  destinations?: string[];
}) {
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-2">
      <code className="break-all rounded-sm border bg-muted/40 px-1.5 py-0.5">{name}</code>
      {!!destinations?.length && (
        <span className="flex min-w-0 items-center gap-2 text-muted-foreground">
          <ArrowRight className="size-3.5 shrink-0" />
          <code className="break-all">{destinations.join(', ')}</code>
        </span>
      )}
      {lines.length > 0 && (
        <>
          <span className="text-muted-foreground">
            {lines.length} {lines.length === 1 ? 'reference' : 'references'}
          </span>
          <ReferenceLines lines={lines} goTo={goTo} />
        </>
      )}
    </div>
  );
}

export function ReferenceLines({ lines, goTo }: { lines: number[]; goTo: (line: number) => void }) {
  const [index, setIndex] = useState(0);
  const unique = [...new Set(lines)];
  const current = Math.min(index, unique.length - 1);
  const step = (delta: number) => {
    const next = (current + delta + unique.length) % unique.length;
    setIndex(next);
    goTo(unique[next]);
  };
  return (
    <div className="inline-flex items-center gap-1">
      {unique.length > 1 && (
        <Button
          variant="ghost"
          type="button"
          size="icon-xs"
          aria-label="Previous reference line"
          onClick={() => step(-1)}>
          <ChevronLeft />
        </Button>
      )}
      <button className="text-xs text-primary hover:underline" type="button" onClick={() => goTo(unique[current])}>
        Line {unique[current]}
      </button>
      {unique.length > 1 && (
        <Button variant="ghost" type="button" size="icon-xs" aria-label="Next reference line" onClick={() => step(1)}>
          <ChevronRight />
        </Button>
      )}
    </div>
  );
}

export function ReferenceSection({
  title,
  count,
  expanded,
  summary,
  children,
}: {
  title: string;
  count: number;
  expanded: boolean;
  summary?: ReactNode;
  children: ReactNode;
}) {
  return (
    <details open={expanded} className="group/bindings border-t text-xs">
      <summary className="flex cursor-pointer list-none flex-wrap items-center gap-2 px-4 py-2.5 font-medium">
        <ChevronDown className="size-3.5 -rotate-90 text-muted-foreground transition-transform group-open/bindings:rotate-0 motion-reduce:transition-none" />
        {title}
        <Badge variant="secondary" className="px-1.5 py-0 tabular-nums">
          {count}
        </Badge>
        {summary}
      </summary>
      {children}
    </details>
  );
}
