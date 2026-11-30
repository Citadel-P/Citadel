import { toast } from 'sonner';
import { runWithProgress } from './action-feedback';

it('clears progress without an error when a slow request is cancelled', async () => {
  const loading = vi.spyOn(toast, 'loading');
  const dismiss = vi.spyOn(toast, 'dismiss');
  const failure = vi.spyOn(toast, 'error');
  const request = () =>
    new Promise<void>((_, reject) => setTimeout(() => reject(new DOMException('cancelled', 'AbortError')), 600));
  await expect(runWithProgress({ title: 'Sync', resources: { name: 'demo' } }, request)).rejects.toThrow('cancelled');
  expect(dismiss).toHaveBeenCalledWith((loading.mock.calls[0][1] as { id: string }).id);
  expect(failure).not.toHaveBeenCalled();
});
