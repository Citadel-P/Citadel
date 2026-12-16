import { Boxes, TriangleAlert } from 'lucide-react';
import { memo, useMemo } from 'react';
import { cn } from '@/lib/utils';

const reasonToken = /(`[^`\n]+`|--[a-z][\w-]*(?:=[\w:.\-/]+)?|\b[A-Z][a-z]+(?:[A-Z][a-z]+)+\b)/g;

function FindingReason({ reason }: { reason: string }) {
  return (
    <>
      {reason.split(reasonToken).map((part, index) =>
        index % 2 ? (
          <code
            key={index}
            className="inline-block max-w-full rounded-sm bg-muted px-1 font-mono text-[0.9em] wrap-anywhere text-foreground">
            {part.startsWith('`') ? part.slice(1, -1) : part}
          </code>
        ) : (
          part
        ),
      )}
    </>
  );
}

// Compose operations use "Service web: …", runtime observations use "web — …".
const servicePrefix = /^(?:Service ([\w.*-]+):\s+|([\w.*-]+) — )/;
const remedySplit = /^(.*?[.!?])\s+([A-Z].*)$/s;

const privilegeSetting =
  'No-new-privileges is off. Enable Prevent privilege escalation under Config → Security, then redeploy.';
const cgroupSetting =
  'This container shares its cgroup namespace with the host. Select Private under Config → Security, then redeploy.';

// Only shorten known remedies. Enforced protections and Swarm templates can
// require a different action even when they describe the same symptom.
function describeFinding(message: string) {
  switch (message) {
    case 'cgroup: Citadel could not verify a private namespace for this service. Set `cgroup: private` in the Compose service definition.':
      return { rule: 'cgroup', issue: 'Private cgroup namespace unverified.', remedy: 'Set `cgroup: private`.' };
    case 'cgroup: this service shares its cgroup namespace. Set `cgroup: private` in the Compose service definition.':
      return { rule: 'cgroup', issue: 'Shared cgroup namespace.', remedy: 'Set `cgroup: private`.' };
    case 'security_opt: this service lacks no-new-privileges. Add "no-new-privileges:true" to its security_opt list.':
    case 'No-new-privileges is off. For a Standalone Stack, add no-new-privileges to the service’s security_opt list and redeploy.':
      return {
        rule: 'no-new-privileges',
        issue: 'No-new-privileges is disabled.',
        remedy: 'Add `no-new-privileges:true` to `security_opt`.',
      };
    case 'This container shares its cgroup namespace with the host. For a Standalone Stack, set cgroup: private on the service and redeploy.':
      return {
        rule: 'cgroup',
        issue: 'Cgroup namespace is shared with the host.',
        remedy: 'Set `cgroup: private`.',
      };
    case privilegeSetting:
      return {
        issue: 'No-new-privileges is disabled.',
        remedy: (
          <>
            Enable <strong>Prevent privilege escalation</strong>.
          </>
        ),
        deploymentSecurity: true,
      };
    case cgroupSetting:
      return {
        issue: 'Cgroup namespace is shared with the host.',
        remedy: (
          <>
            Set <strong>Cgroup namespace</strong> to <strong>Private</strong>.
          </>
        ),
        deploymentSecurity: true,
      };
    default:
      return { issue: message };
  }
}

function splitFinding(reason: string) {
  const match = servicePrefix.exec(reason);
  return { service: match ? (match[1] ?? match[2]) : '', message: match ? reason.slice(match[0].length) : reason };
}

// Only compare known Compose rules within the same service. For other
// findings retain any difference in the message, including limits and remedies.
function findingKey(reason: string) {
  const { service, message } = splitFinding(reason);
  const rule = service && !service.includes('*') && describeFinding(message).rule;
  return rule ? `${service}:rule:${rule}` : `${service}:message:${message}`;
}

export function additionalOperationFindings(reasons: string[], current: string[]) {
  const observed = new Set(current.map(findingKey));
  return reasons.filter((reason) => !observed.has(findingKey(reason)));
}

export function deploymentSecurityPath(path: string | undefined, reasons: string[]) {
  if (
    !path ||
    !reasons.some((reason) => {
      const { message } = splitFinding(reason);
      return message === privilegeSetting || message === cgroupSetting;
    })
  )
    return;
  return `${path}?section=security#config`;
}

export function groupFindings(reasons: string[], original = false) {
  const groups = new Map<string, ReturnType<typeof describeFinding>[]>();
  const unique = new Set(reasons);
  let deploymentSecurity = false;
  for (const reason of unique) {
    const { service, message } = splitFinding(reason);
    const finding = original ? { issue: message } : describeFinding(message);
    deploymentSecurity ||= !!finding.deploymentSecurity;
    const items = groups.get(service) ?? [];
    items.push(finding);
    groups.set(service, items);
  }
  return { groups, count: unique.size, deploymentSecurity };
}

export function FindingGroups({
  groups,
  deploymentSecurity,
  layout = 'default',
}: ReturnType<typeof groupFindings> & { layout?: 'default' | 'compact' | 'sheet' }) {
  const compact = layout === 'compact';
  const sheet = layout === 'sheet';
  return (
    <div className={cn('wrap-anywhere', sheet ? 'space-y-4' : 'space-y-3')}>
      {Array.from(groups, ([service, items]) => (
        <div key={service} className={sheet ? 'space-y-3' : 'space-y-1'}>
          {(service || groups.size > 1) && (
            <div className="flex items-baseline gap-2">
              {sheet && service && (
                <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
                  <Boxes aria-hidden className="size-3.5 self-center" />
                  Service
                </span>
              )}
              <span className="font-medium text-foreground">{service || 'Other findings'}</span>
              {groups.size > 1 && (
                <span className="shrink-0 text-xs text-muted-foreground">
                  {items.length} {items.length === 1 ? 'finding' : 'findings'}
                </span>
              )}
            </div>
          )}
          <ul
            className={cn(sheet ? 'space-y-3' : 'space-y-1.5', compact && 'list-disc pl-4 marker:text-status-warning')}>
            {items.map((item, index) => {
              const split = !compact && !item.remedy ? remedySplit.exec(item.issue) : null;
              const remedy = item.remedy ?? split?.[2];
              return (
                <li key={index} className={cn('whitespace-pre-wrap', !compact && 'flex items-start gap-2')}>
                  {!compact && <TriangleAlert aria-hidden className="mt-0.5 size-3.5 shrink-0 text-status-warning" />}
                  <span className="min-w-0">
                    <span className={cn(!compact && 'text-foreground', sheet && 'font-medium')}>
                      <FindingReason reason={split?.[1] ?? item.issue} />
                    </span>
                    {remedy && (
                      <span
                        className={cn(
                          'text-muted-foreground [&_strong]:font-medium [&_strong]:text-foreground',
                          !compact && 'block',
                          sheet && 'mt-0.5',
                        )}>
                        {compact && ' '}
                        {typeof remedy === 'string' ? <FindingReason reason={remedy} /> : remedy}
                      </span>
                    )}
                  </span>
                </li>
              );
            })}
          </ul>
        </div>
      ))}
      {deploymentSecurity && <p className="border-t pt-3 font-medium text-foreground">Config → Advanced → Security</p>}
    </div>
  );
}

export const FindingList = memo(function FindingList({
  reasons,
  original = false,
  layout,
}: {
  reasons: string[];
  original?: boolean;
  layout?: 'default' | 'sheet';
}) {
  const grouped = useMemo(() => groupFindings(reasons, original), [reasons, original]);
  return <FindingGroups {...grouped} layout={layout} />;
});
