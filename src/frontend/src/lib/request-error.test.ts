import { toast } from 'sonner';
import { canShowCachedResource, notifyRequestError, requestErrorMessage, responseError } from './request-error';

describe('request failure feedback', () => {
  it('shows update maintenance as information and other unavailable responses as errors', () => {
    const info = vi.spyOn(toast, 'info');
    const failure = vi.spyOn(toast, 'error');
    const detail = 'Citadel is preparing an update. New work is temporarily unavailable.';
    notifyRequestError({ status: 503, error: { type: 'maintenance', detail } }, { id: 'action', title: 'Run failed' });
    expect(info).toHaveBeenCalledWith('Update maintenance', { id: 'action', description: detail });
    expect(failure).not.toHaveBeenCalled();

    notifyRequestError({ status: 503, error: { type: 'unavailable', detail: 'Agent unreachable.' } });
    expect(failure).toHaveBeenCalledWith('Request failed', { description: 'Agent unreachable.' });
    expect(info).toHaveBeenCalledTimes(1);
  });

  it('ignores deliberate cancellation without hiding timeouts or network failures', () => {
    const notice = vi.spyOn(toast, 'error');
    notifyRequestError(new DOMException('Request cancelled', 'AbortError'));
    notifyRequestError({ name: 'AbortError', message: 'Cross-realm cancellation' });
    expect(notice).not.toHaveBeenCalled();
    notifyRequestError(new DOMException('Request timed out', 'TimeoutError'));
    notifyRequestError(new TypeError('Failed to fetch'));
    expect(notice).toHaveBeenCalledTimes(2);
  });

  it('keeps field validation details and provides a network fallback', () => {
    expect(requestErrorMessage({ status: 400, error: { errors: { name: ['Name is required.'] } } })).toBe(
      'Name is required.',
    );
    expect(requestErrorMessage(new TypeError('Failed to fetch'))).toContain('Check your connection');
    expect(canShowCachedResource({ status: 403 })).toBe(false);
    expect(canShowCachedResource({ status: 503 })).toBe(true);
  });

  it('explains runtime permission denials and keeps the fallback for other 403 responses', async () => {
    const type = 'https://citadel.dev/problems/forbidden';
    const detail = 'Host bind mounts require an administrator to start this container.';
    const denied = await responseError(new Response(JSON.stringify({ type, detail }), { status: 403 }));
    expect(denied.message).toBe(detail);
    const notice = vi.spyOn(toast, 'error');
    notifyRequestError(denied);
    expect(notice).toHaveBeenCalledWith('Request failed', { description: detail });
    for (const problem of [
      { type: 'forbidden', detail: 'Ordinary authorization failure' },
      { type, detail: '  ' },
      {},
    ]) {
      expect(requestErrorMessage({ status: 403, error: problem })).toBe(
        'You do not have permission to access this resource.',
      );
    }
  });

  it('deduplicates the same rejection but reports a later failed attempt', () => {
    vi.useFakeTimers();
    try {
      const notice = vi.spyOn(toast, 'error');
      const error = new TypeError('Failed to fetch');
      notifyRequestError(error);
      notifyRequestError(error);
      expect(notice).toHaveBeenCalledTimes(1);
      vi.runAllTimers();
      notifyRequestError(error);
      expect(notice).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it('reads Core problem details from a failed streamed response', async () => {
    const problem = new Response(
      JSON.stringify({ title: 'Conflict', status: 409, detail: 'The deployment is already applying.' }),
      {
        status: 409,
        headers: { 'Content-Type': 'application/problem+json' },
      },
    );
    const error = await responseError(problem);
    expect(error.status).toBe(409);
    expect(error.message).toBe('The deployment is already applying.');
    expect(requestErrorMessage(error)).toBe('The deployment is already applying.');
    expect(requestErrorMessage(error)).not.toContain('Check your connection');

    expect((await responseError(new Response('Gateway timeout', { status: 504 }))).message).toBe('Gateway timeout');
    expect((await responseError(new Response('', { status: 502 }))).message).toBe(
      'The request failed with status 502.',
    );
  });

  it('titles a failure with the action and replaces its progress toast', () => {
    const notice = vi.spyOn(toast, 'error');
    notifyRequestError(
      { status: 500, error: { detail: 'Agent unreachable.' } },
      { title: 'Resume failed for redis', id: 'run-1' },
    );
    expect(notice).toHaveBeenCalledWith('Resume failed for redis', { id: 'run-1', description: 'Agent unreachable.' });
  });
});
