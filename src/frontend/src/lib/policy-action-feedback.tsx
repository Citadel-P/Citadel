import type { ContainerActionOutcomeView } from '@/api/generated/api.types';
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
  toast.warning(summary, {
    id,
    duration: Infinity,
    closeButton: true,
    description: (
      <details>
        <summary className="cursor-pointer">View details</summary>
        <ul className="mt-2 max-h-56 list-disc space-y-1 overflow-y-auto pl-4">
          {details.map(({ key, target, message, affectedMembers }) => (
            <li key={key}>
              {target && `${target} — `}
              {message}
              {affectedMembers > 1 && ` (${affectedMembers} containers)`}
            </li>
          ))}
        </ul>
      </details>
    ),
  });
  return true;
}
