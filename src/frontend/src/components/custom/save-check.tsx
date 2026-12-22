import { Check } from 'lucide-react';

export function SaveCheck({ saved, label }: { saved: boolean; label: string }) {
  return (
    <span
      role="status"
      className="inline-flex min-w-14 shrink-0 items-center gap-1 text-xs font-normal text-status-success-foreground">
      {saved && (
        <>
          <Check
            aria-hidden
            className="size-4 text-status-success motion-safe:animate-in motion-safe:fade-in"
            strokeWidth={2.5}
          />
          <span aria-hidden>Saved</span>
          <span className="sr-only">{label} saved</span>
        </>
      )}
    </span>
  );
}
