import { getValidationErrors } from '@/hooks/useGetValidationErrors';
import { toast } from 'sonner';

export function requestErrorStatus(error: unknown): number | undefined {
  const response = error as { status?: number; error?: { status?: number } } | null;
  return response?.status ?? response?.error?.status;
}

export function isMaintenanceError(error: unknown): boolean {
  const problem = (error as { error?: { type?: string } } | null)?.error;
  return requestErrorStatus(error) === 503 && problem?.type === 'maintenance';
}

export function canShowCachedResource(error: unknown): boolean {
  return ![401, 403, 404].includes(requestErrorStatus(error) ?? 0);
}

export function requestErrorMessage(error: unknown): string {
  const status = requestErrorStatus(error);
  if (status === 401) return 'Your session has expired. Sign in again to continue.';
  const problem = (error as { error?: ProblemBody } | null)?.error;
  if (status === 403) {
    if (problem?.type === 'https://citadel.dev/problems/forbidden' && typeof problem.detail === 'string') {
      const detail = problem.detail.trim();
      if (detail) return detail;
    }
    return 'You do not have permission to access this resource.';
  }
  if (status === 404) return 'This resource could not be found. It may have been removed.';
  if (status === 400 && problem?.errors) return getValidationErrors(problem) || 'Check the form for validation errors.';
  if (problem?.detail) return problem.detail;
  if (problem?.title) return problem.title;
  return 'The request could not be completed. Check your connection and try again.';
}

type ProblemBody = { detail?: string; title?: string; errors?: Record<string, string[]>; type?: string };

export async function responseError(response: Response): Promise<Error & { status: number; error?: ProblemBody }> {
  const text = await response.text().catch(() => '');
  let problem: ProblemBody | undefined;
  try {
    const parsed: unknown = text ? JSON.parse(text) : undefined;
    problem = parsed && typeof parsed === 'object' ? (parsed as ProblemBody) : undefined;
  } catch {
    problem = undefined;
  }
  const error = Object.assign(new Error(''), { status: response.status, error: problem });
  error.message = problem
    ? requestErrorMessage(error)
    : text.trim() || `The request failed with status ${response.status}.`;
  return error;
}

// A mutation can reach both the cache subscriber and a confirmation handler.
// Report the same rejection once without swallowing it or closing the dialog.
const reported = new WeakSet<object>();
export function notifyRequestError(error: unknown, options?: { title?: string; id?: string | number }): boolean {
  if (error && typeof error === 'object' && 'name' in error && error.name === 'AbortError') return false;
  if (typeof error === 'object' && error !== null) {
    if (reported.has(error)) return false;
    reported.add(error);
    setTimeout(() => reported.delete(error), 0);
  }
  const feedback = { id: options?.id, description: requestErrorMessage(error) };
  if (isMaintenanceError(error)) {
    toast.info('Update maintenance', feedback);
  } else {
    toast.error(options?.title ?? 'Request failed', feedback);
  }
  return true;
}
