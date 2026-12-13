import { CornerDownRight } from 'lucide-react';

const reasonToken = /(--[a-z][\w-]*(?:=[\w:.\-/]+)?|\b[A-Z][a-z]+(?:[A-Z][a-z]+)+\b)/g;

export function FindingReason({ reason }: { reason: string }) {
  return (
    <>
      {reason.split(reasonToken).map((part, index) =>
        index % 2 ? (
          <code key={index} className="rounded-sm bg-muted px-1 font-mono text-[0.9em] break-all">
            {part}
          </code>
        ) : (
          part
        ),
      )}
    </>
  );
}

const servicePrefix = /^(?:Service ([\w.-]+): |([\w.-]+) — )/;
const remedySplit = /^(.*?[.!?])\s+([A-Z].*)$/s;

function groupByService(reasons: string[]) {
  const groups = new Map<string, string[]>();
  for (const reason of reasons) {
    const match = servicePrefix.exec(reason);
    const service = match ? (match[1] ?? match[2]) : '';
    const text = match ? reason.slice(match[0].length) : reason;
    groups.set(service, [...(groups.get(service) ?? []), text]);
  }
  return [...groups];
}

export function FindingList({ reasons }: { reasons: string[] }) {
  return (
    <div className="space-y-2">
      {groupByService(reasons).map(([service, items]) => (
        <div key={service} className="space-y-1">
          {service && <p className="font-medium text-foreground">{service}</p>}
          <ul className="space-y-1">
            {items.map((reason) => {
              const [, issue, remedy] = remedySplit.exec(reason) ?? [reason, reason];
              return (
                <li key={reason} className="flex items-start gap-2">
                  <CornerDownRight aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
                  <span className="min-w-0">
                    <span className="text-foreground">
                      <FindingReason reason={issue} />
                    </span>
                    {remedy && (
                      <span className="block">
                        <FindingReason reason={remedy} />
                      </span>
                    )}
                  </span>
                </li>
              );
            })}
          </ul>
        </div>
      ))}
    </div>
  );
}
