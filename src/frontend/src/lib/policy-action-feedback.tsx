import type { ContainerActionOutcomeView } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { ChevronDown, ChevronRight } from 'lucide-react';
import type { ReactElement, ReactNode } from 'react';
import { toast } from 'sonner';

const actions: Record<string, [string, string]> = {
  startDeployments: ['Deployment', 'started'],
  restartDeployments: ['Deployment', 'restarted'],
  resumeDeployments: ['Deployment', 'resumed'],
  startContainers: ['Container', 'started'],
  restartContainers: ['Container', 'restarted'],
  unpauseContainers: ['Container', 'resumed'],
  startStacks: ['Stack', 'started'],
  restartStacks: ['Stack', 'restarted'],
  resumeStacks: ['Stack', 'resumed'],
};

export function showPolicyFindingsToast(
  kind: 'warning' | 'info' | 'error',
  title: string,
  findings: ReactNode,
  toastId?: string,
) {
  // Open details keep the toast until the user closes or collapses it.
  const options = (expanded: boolean) => ({ duration: expanded ? Infinity : 10_000, closeButton: true });
  // Updating the description lets Sonner remeasure the toast and its stack.
  const description = (expanded: boolean): ReactElement => {
    const Chevron = expanded ? ChevronDown : ChevronRight;
    return (
      <>
        <Button
          variant="link"
          size="xs"
          className="h-auto px-0 has-[>svg]:px-0"
          aria-expanded={expanded}
          onClick={() => toast[kind](title, { ...options(!expanded), id, description: description(!expanded) })}>
          <Chevron aria-hidden="true" />
          {expanded ? 'Hide details' : 'View details'}
        </Button>
        {expanded && (
          <ul className="mt-2 max-h-[min(14rem,40dvh)] list-disc space-y-1 overflow-y-auto wrap-anywhere pl-4">
            {findings}
          </ul>
        )}
      </>
    );
  };
  const id = toast[kind](title, { ...options(false), id: toastId, description: description(false) });
}

export function showPolicyActionFeedback(operation: string, result: unknown, resources: unknown, id: string) {
  const action = actions[operation];
  if (!action || !result || typeof result !== 'object' || !('data' in result)) return false;
  const data = result.data as ContainerActionOutcomeView | undefined;
  if (!data?.policyFindings?.length) return false;
  const [resource, verb] = action;
  const count = Array.isArray(resources) ? resources.length : 1;
  const affected = new Set(data.policyFindings.map((item) => item.resourceId));
  const details = data.policyFindings.flatMap((item) =>
    item.violations.map(({ message, affectedMembers }) => ({
      key: JSON.stringify([item.resourceId, item.service, message]),
      target: [item.resourceName, item.service].filter(Boolean).join(' · '),
      message,
      affectedMembers,
    })),
  );
  if (!details.length) return false;
  const findings = `${details.length} policy violation${details.length === 1 ? '' : 's'}`;
  const summary =
    count > 1
      ? `${count} ${resource}s ${verb}. ${affected.size} ${resource}${affected.size === 1 ? ' has' : 's have'} ${findings}.`
      : `${resource} ${verb} with ${findings}.`;
  showPolicyFindingsToast(
    'warning',
    summary,
    details.map(({ key, target, message, affectedMembers }) => (
      <li key={key}>
        {target && `${target} — `}
        {message}
        {affectedMembers > 1 && ` (${affectedMembers} containers)`}
      </li>
    )),
    id,
  );
  return true;
}
