import { useState } from 'react';
import { ChevronLeft, ChevronRight } from 'lucide-react';
import { Button } from '@/components/ui/button';
import type { FileBinding } from '@/api/generated/api.types';
import type { bindingReview } from '@/lib/file-bindings';

export function FileBindingReview({
  review,
  links,
  editable,
  change,
  goTo,
}: {
  review: ReturnType<typeof bindingReview>;
  links: FileBinding[];
  editable: boolean;
  change: (links: FileBinding[]) => void;
  goTo: (line: number) => void;
}) {
  const { rows } = review;
  if (!rows.length) return null;
  const matches = rows.filter((row) => row.proposed && !row.linked && !row.stale);
  const needsReview = rows.some((row) => row.stale);
  return (
    <details key={String(needsReview)} open={needsReview || matches.length > 0} className="border-t px-3 py-2 text-sm">
      <summary className="cursor-pointer font-medium">Referenced bindings ({rows.length})</summary>
      <div className="mt-2 max-h-80 divide-y overflow-y-auto">
        {rows.map((row) => {
          const remaining = () => links.filter((link) => link.name !== row.name);
          return (
            <div key={String(row.local) + row.name} className="flex flex-wrap items-center gap-2 py-2">
              <code className="break-all">{row.name}</code>
              {row.destinations.length > 0 && (
                <span className="break-all text-muted-foreground">→ {row.destinations.join(', ')}</span>
              )}
              <span className="text-xs text-muted-foreground">
                {row.lines.length} {row.lines.length === 1 ? 'reference' : 'references'}
              </span>
              <ReferenceLines lines={row.lines} goTo={goTo} />
              <span className="ml-auto text-xs">
                {row.local ? 'Local file' : row.stale ? 'Review source' : row.linked ? 'Linked' : 'Native'}
              </span>
              {row.blocked && (
                <span className="text-xs text-muted-foreground">
                  Secret links require a service-only environment file
                </span>
              )}
              {row.proposed && (
                <span className="text-xs">
                  {row.proposed.scope} {row.proposed.kind.toLowerCase()}
                </span>
              )}
              {editable && row.proposed && !row.linked && (
                <Button
                  variant="outline"
                  type="button"
                  size="xs"
                  onClick={() => change([...remaining(), row.proposed!])}>
                  {row.stale ? 'Confirm source' : 'Link'}
                </Button>
              )}
              {editable && (row.linked || row.stale) && (
                <Button variant="ghost" type="button" size="xs" onClick={() => change(remaining())}>
                  Keep native
                </Button>
              )}
            </div>
          );
        })}
      </div>
      {editable && matches.length > 0 && (
        <div className="flex flex-wrap items-center gap-3 border-t pt-2">
          <span className="text-xs text-muted-foreground">
            Only linked names resolve through Citadel. Other expressions keep their native behavior.
          </span>
          {matches.length > 1 && (
            <Button
              type="button"
              size="xs"
              variant="outline"
              className="ml-auto"
              onClick={() => change([...links, ...matches.map((row) => row.proposed!)])}>
              Link all ({matches.length})
            </Button>
          )}
        </div>
      )}
    </details>
  );
}

function ReferenceLines({ lines, goTo }: { lines: number[]; goTo: (line: number) => void }) {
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
