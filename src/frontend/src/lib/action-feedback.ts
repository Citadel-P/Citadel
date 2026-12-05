import { showPolicyActionFeedback } from './policy-action-feedback';
import { notifyRequestError } from '@/lib/request-error';
import { toast } from 'sonner';

export const ownsErrorFeedback = { meta: { suppressErrorToast: true } };

let progressSequence = 0;

export function actionTargetName(resources: unknown): string {
  const items = (Array.isArray(resources) ? resources : [resources]) as ({ name?: string | null } | undefined)[];
  if (items.length === 1) return items[0]?.name || '1 resource';
  return `${items.length} resources`;
}

export async function runWithProgress<T>(
  {
    title,
    resources,
    successMessage,
    operation,
  }: { title: string; resources: unknown; successMessage?: string; operation?: string },
  request: () => Promise<T>,
): Promise<T> {
  const name = actionTargetName(resources);
  const id = `action-${++progressSequence}`;
  const timer = setTimeout(() => toast.loading(`${title} in progress`, { id, description: name }), 400);
  try {
    const result = await request();
    if (operation && showPolicyActionFeedback(operation, result, resources, id)) return result;
    // Sonner merges updates to a toast, so the progress description has to be cleared.
    if (successMessage) toast.success(successMessage, { id, description: undefined });
    else toast.dismiss(id);
    return result;
  } catch (error) {
    if (!notifyRequestError(error, { title: `${title} failed for ${name}`, id })) toast.dismiss(id);
    throw error;
  } finally {
    clearTimeout(timer);
  }
}

export async function runFollowUp(title: string, resources: unknown, followUp: () => unknown) {
  try {
    await followUp();
  } catch (error) {
    console.error(`${title} succeeded, but its follow-up failed:`, error);
    toast.warning(`${title} completed for ${actionTargetName(resources)}, but this page could not update`, {
      description: 'Reload the page to see the current state.',
    });
  }
}
